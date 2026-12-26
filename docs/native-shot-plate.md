# Verified native shot plate turnover

`export_native_shot_plate` delivers an original-picture shot **with actual
native picture handles** and an exact editorial-to-plate mapping for VFX
turnover. It is not an export of the edited/composited sequence, proxy, frame
blend, retime or whole-source transcode. It creates an all-intra lossless H.264
MOV, a separate exact source/record clock manifest, and changes neither the
project nor the original. This is a lossless decoded YUV plate/reference
profile, not scene-linear EXR or a complete DCC interchange.

```json
{"clip_id":"clip7","output_dir":"/absolute/new-shot-folder",
 "handle_frames_before":8,"handle_frames_after":8,"raw_source_only":true}
```

Pin the original asset with `pin_original_media` first. The explicit selected
clip must be top-level, ordinary forward 1x timed local media with its record
start, displayed duration and source in exactly on the rational project frame
lattice. Retime, reverse, freeze, posterize, off-lattice placement and audio-only
clips are refused. Project-rate numerator/denominator must be supported exactly
(current integer or common NTSC project clocks, 1–120 fps). No half-frame or
millisecond rounding supplies a missing edit boundary. The original must have
one progressive constant-raster video stream with exactly zero native video
and container start, a known exclusive final picture boundary, strictly
increasing actual decoded presentation timestamps, and supported lossless
all-intra planar 8/10-bit YUV coding/raster/color metadata. Alpha-bearing,
unsupported depth/layout, multiple video streams, interlacing, changing frame
metadata, rotation/HDR side data and ambiguous origins fail; there is no
implicit RGB/alpha/bit-depth conversion or guessed color tag.

Requested left/right handles count **whole unused native pictures**, not
project frames. The source half-open interval `[in,out)` determines all
native decoded picture intervals intersecting the shot; a partially used
native picture belongs to the shot, not a handle. If the source only has
fewer complete surrounding pictures than requested, the whole operation
fails rather than silently clipping or inventing handles. Requested handles
are explicitly 0–1000 each, output at most 20,000 native pictures (including
handles); original full source indexing/hashing at most 100,000 native
pictures. Export deadline, session budgets and `max_output_mib` (16–32768,
default 4096) apply.

## Distinct clocks, no omitted native picture

For long-GOP, B-frame, variable-frame-rate or mixed-rate camera material,
**native decoded presentation ordinals** select the plate. The plate contains
exactly one decoded picture for every contiguous native ordinal in the shot
plus handles. The uniform output picture clock is an *ordinal frame-number
sequence* at the exact project rate; it is deliberately **not** the original
VFR playback clock and must not be mistaken for a conventional CFR-conformed
edit. The filter selects ordinal frames, assigns successive timestamps at the
project rational rate, and uses passthrough; no fps resampler, duplicated
padding, interpolated pictures, dropped ordinals, or proxy is used. If the
encoder/container cannot write exactly the required count, decoded sample
hashes and rational per-picture PTS/durations, publication fails.

`plate-map.json` explicitly retains:

- Stable clip, track, and original asset IDs, original basename, SHA-256 and
  byte count (the exact original is checked again immediately before
  publishing). No camera absolute host path is used as the plate identity;
  original source/container timecode tags, if present, are descriptive only.
- Original video rational time base, zero origin, exclusive native extent,
  each exported source ordinal and its original PTS and exclusive presentation
  interval end (not nominal-rate timing), every actual decoded-picture SHA.
- Exact project-rate source in/out and record start/out frame ticks; every
  record-frame sample mapped to the native picture ordinal that contains its
  time and the corresponding 0-based plate index and conventional VFX plate
  frame number. First selected native shot picture is frame 1001, pre-handle
  first plate number is `1001 - handle_frames_before`.
- Explicit raw plate scope: no clip transforms, clip/project effects, masks,
  transitions, audio or ancillary metadata applied/carried; actual omitted
  audio/ancillary stream counts. Source raster dimensions, SAR, sample
  format, supported range/matrix/primaries/transfer/chroma tags retained and
  independently checked. The input/output decoded samples (not compressed
  camera bytes) must be identical at every plate picture. All output PTS
  and durations are checked on the rational ordinal clock.
- Output MOV full file SHA-256/byte count and verification status. Final
  manifest digest returned alongside output digest. Parent directory sync
  is reported honestly where supported.

Use the record-frame map, not the plate movie's ordinal playing duration, to
retime a returned VFX plate to the original edit. Example: native 10fps camera
has presentation pictures at 0.3, 0.4 and 0.6s because 0.5s native picture is
absent. Four 10fps project samples from 0.3 to 0.6 map to native ordinals
`3,4,4,5`. Plate retains native pictures `3,4,5` once each plus handles, not a
new duplicate frame for the project hold. The manifest explicitly records
that native ordinal 4 covers [0.4,0.6) and that two record samples refer to it.

A private sibling staging directory contains the verified movie and digest
manifest until all checks complete, then same-volume no-replace publication
makes the complete directory visible on Linux/Windows. An existing output
path, incomplete decode, false identity or exceeded bounds cannot overwrite
or expose a partial result. Original files must not be modified during the
admitted operation; this is not a filesystem snapshot guarantee.

## Acceptance

The integration gate `native_shot_plate` creates real H.264 VFR material with
B-frames, a missing 0.5 second native picture and explicit BT.709 tags, plus
original test PCM. It selects a four-project-frame shot at timeline frame 12,
source frame 3, two native handles before and after. Independent FFmpeg raw
sample decode must show exactly seven original native pictures (ordinals
1–7) in the plate, with true rational ordinal PTS 0–6 and verified unchanged
source pixel tags. Record sample ordinals are `3,4,4,5`, plate frame numbers
`1001,1002,1002,1003`. It also checks that omitted sound is recorded rather
than slipped, output and manifest digests, no overwrite or source/session
mutation/undo changes, insufficient handles, explicit raw authorization,
missing pin, retime refusal and actual valid same-size/same-mtime changed
original rejection. Independent FFmpeg proof of the ordinal filter is saved
separately from native Kimo integration execution; no claim of film-studio
parity or general EXR/color-managed VFX delivery is implied.

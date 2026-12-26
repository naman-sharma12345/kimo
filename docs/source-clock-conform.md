# Native source-clock video conform

Use conform_source_media for an existing timed media asset that needs a
verified constant-rate editing copy. It never edits the original, replaces an
asset, or changes timeline state.

Example arguments:

    {"asset_id":"asset12","output_dir":"D:/edits/take12-conform",
     "fps_num":24000,"fps_den":1001,"audio_mode":"keep","max_output_mib":4096}

The output directory must be new, with an existing parent. Omit both FPS
arguments to use an exact supported project rate. Import the resulting
conformed.mov with the normal media importer. The directory also contains
frame-map.json, a complete record of original decoded picture ordinals,
PTS/time base, each half-open presentation interval, decoded SHA-256 evidence
and the exact output-frame ranges using each source picture.

For output frame **n**, the source is the last native decoded presentation
timestamp not later than **n × rate_den/rate_num**, measured relative to the
first decoded source picture. Output frame count covers the known native
picture extent. This is a presentation hold, not nearest-frame interpolation,
optical flow, or approximate timestamp seeking. Non-sampled source pictures
are reported as dropped; held pictures are reported as repeats. A nonzero
source origin remains in the frame map but is normalized to zero in the copy.

The MOV uses all-intra lossless H.264 at the original supported YUV
8-/10-bit raster, plus exact rational MOV media timestamps. The encoder must
actually support the pixel format; unavailable formats or mismatching color
tags fail rather than convert or substitute quality. Kimo independently
decodes and verifies every output picture SHA-256 against the intended native
source picture, and verifies each output timestamp, duration, raster and color
metadata. The all-intra copy is intended for Kimo editing, not a guarantee of
interchange support by every other NLE.

audio_mode=keep (default) requires either no audio or exactly one mono/stereo
audio stream whose decoded timestamps form a continuous native sample clock
with the same first presentation origin as video. The copy uses 48 kHz float
PCM, resampling if necessary and trimming or padding silence only at the
picture extent. Every decoded audio sample is independently hashed and the
output sample count/channel identity checked. Offset audio, gaps, multiple
streams and unknown clocks fail unless explicitly omitted via audio_mode=omit.
This does not invent synchronization.

Current bounds: 100,000 source and output pictures each, exact 1–120 fps
output rational, bounded process capture, raster/session budgets and caller
byte ceiling. Unsupported alpha/RGB formats, interlaced/variable raster,
unknown last-frame extent, unsupported color/stream or frame side data
(including rotation and HDR mastering metadata) are rejected. Ancillary
streams, chapters, arbitrary camera metadata and unregistered codec SEI
messages are not copied; original source timecode tag and presentation origin
are retained in the map. The encoder/hashing passes use originals, not preview
proxies. A failed or canceled job removes its private stage and does not
publish partial media. Source and staged output stamps are checked before
publishing the complete directory.

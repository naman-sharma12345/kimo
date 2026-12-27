# Exact source sound-channel conform

A production sound roll often carries separate boom, lavalier, room, reference
and timecode tracks in one PCM file. Ordinary stereo playback may downmix
that file, so it is not a reliable means of selecting the original microphone
words. `extract_audio_source_channels` is a file-based native conform primitive:
it emits the explicitly selected original channel ordinals before any stereo
routing, codec conversion, sample-rate conversion, normalization or clip DSP.

## Supported source contract

- Local original `.wav` / `.wave` asset with a valid, explicit
  `pin_original_media` full-file SHA-256 identity.
- Native 48 kHz, one to 32 stored channels. Integer PCM16/24/32 or IEEE
  float32; selected float32 words must be finite. Classic WAVE or
  WAVEFORMATEXTENSIBLE with matching valid/container bits and consistent
  channel mask (zero is allowed for positional recorder tracks).
- RIFF or canonical RF64 with exact sizes and a single `data` chunk.
  RF64 extended size tables, unusual format extensions, and late/duplicate
  format or BWF metadata are refused instead of guessed.
- Optional BWF version 0/1 `bext` preceding data: copied byte-for-byte,
  including the 64-bit time reference and source coding history (retained as
  source provenance; selected-channel processing is recorded in the receipt). BWF v2+
  is refused because its source-programme loudness metadata cannot
  truthfully be carried over to a channel subset. See
  [EBU Tech 3285](https://tech.ebu.ch/publications/tech3285/).
  Nonblank original OriginatorReference or nonzero v1 UMID also refuses:
  these identify the original file/material, not the new derivative.
  No duplicate original IDs or guessed identifier assignment; a future
  explicit derivative-identity policy would extend this subset.
  See [EBU R099](https://tech.ebu.ch/docs/r/r099.pdf).

One output ordinal creates mono. Two ordinals create stereo in the
explicit L/R order. Repeating an ordinal explicitly duplicates that
microphone on the two output channels. The tool does not infer speaker
roles or microphone identities from ordinal numbers.

## MCP workflow

After importing and pinning the original sound roll:

```json
{"asset_ids":["asset12"]}
```

Call `pin_original_media` with the object above, then call
`extract_audio_source_channels`:

```json
{"asset_id":"asset12","channels":[5,2],"path":"/project/boom-lav.wav"}
```

The result reports the exact original, output file and selected sample-payload
SHA-256, channel ordinals, sample rate, word encoding, native frame count,
source sample extent, BWF time reference if present, and metadata inventory.
The entire source interval is selected, so no sample-offset conversion is
needed when using matching source in-points on the resulting asset.

Import the verified new WAVE with `import_media`, then place it with
`add_audio_clip` and the intended source in-point and record start. To edit
alongside video, mute its embedded soundtrack and explicitly
`link_av_clips` when the existing exact link contract is satisfied. Neither
the BWF time reference nor channel selection silently changes the timeline.
For LTC synchronization use the separate measured LTC tools.

## Safety and limits

The original is never written, renamed, removed or reinterpreted. Input
parsing and full pinned-identity hashing happen over the same byte stream
used to copy the selected words. The canonical final source component must be
a regular file before and after open; Unix open additionally refuses final
symlinks and blocking special files. This is not a claim of race-free
parent path resolution. Actual staged output bytes are independently
hashed before atomic no-overwrite publication. Invalid source, unsupported
metadata, changed pinned content, insufficient output cap or collision
publishes no new file. The default output cap is 8192 MiB (adjust explicitly
within the supported range); RIFF or RF64 is chosen from checked output size.
The 8 MiB working-memory preflight is independent of source duration, not
a claim of measured total process RSS on a long recording.

The selected payload and BWF v0/v1 metadata are exact. Other original
ancillary metadata remains in the pinned original, and every source chunk
is listed with its disposition and byte offset. In particular iXML track
labels and channel-specific peak data are **not** blindly copied into a
different channel layout. The resulting media is an independently
addressable conform source, not a new destructive edit of the source roll.

This initial scope does not extract from MOV/MXF or compressed audio,
resample non-48 kHz sources, recover absent microphones, implement a
general native multichannel track mixer, or recompute loudness metadata.
Integer PCM32 is preserved byte-exactly in the new media file; the
existing float32 timeline mixer is not claimed to preserve its lowest
integer bits after decode.

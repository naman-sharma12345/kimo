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
- Optional BWF version 0/1 `bext` preceding data. By default it is copied
  byte-for-byte when source OriginatorReference is blank and v1 UMID is
  zero, including the 64-bit time reference and source coding history.
  For identified v0/v1 integer PCM16/24 rolls, the explicit derivative
  identity profile below is required. BWF v2+ refuses in both profiles
  because its source-programme loudness metadata cannot truthfully be
  carried over to a channel subset. See
  [EBU Tech 3285](https://tech.ebu.ch/publications/tech3285/).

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

## Explicit derivative identity for identified BWF rolls

Nonblank OriginatorReference and nonzero original v1 UMID identify the
original file/material; copying either onto a channel-derived file would
misrepresent this new media. For integer PCM16/24 sources that have
version 0 or 1 BWF metadata, a facility may **explicitly allocate and
supply a distinct derivative OriginatorReference** before extracting:

```json
{
  "asset_id": "asset12",
  "channels": [5, 2],
  "path": "/project/boom-lav-identified.wav",
  "derivative_identity": {
    "originator": "<actual producer>",
    "originator_reference": "<externally allocated ID>",
    "confirm_allocated_unique": true,
    "omit_umid": true
  }
}
```

Replace both placeholders with the actual producer and actual unique
reference issued by the producer's asset-identity process. The reference
must be 1–32 graphic ASCII bytes without whitespace; the producer must be
1–32 printable ASCII bytes, without leading/trailing spaces. The source's
reference may not be reused (case-insensitive comparison, ignoring its
trailing padding). Kimo neither issues identifiers nor verifies uniqueness
outside the pinned original; the caller's explicit allocation confirmation
is recorded, not treated as a proof of global uniqueness.

The opt-in profile creates **version 0 BWF**, with the supplied producer
and reference padded with NULs when shorter than the fields. It does not
generate UMIDs: the caller selects a v0 file without UMID explicitly.
The original description, origination date/time and 64-bit sample time
reference are preserved unchanged. The complete original metadata remains
in the pinned source; the receipt additionally records the original and
output bext hashes/versions, original producer/reference/UMID raw hex,
the new allocated identity, and the exact appended coding-history row.
Source version 0 reserved bytes and version 1 reserved bytes outside
the UMID must be zero; unknown extensions are not discarded silently.

Existing coding-history bytes are preserved if they form printable ASCII
CRLF rows, with a final CRLF (or no existing history). The profile appends
one row, e.g. for selected 24-bit ordinals [5,2]:

```text
A=PCM,F=48000,W=24,M=stereo,T=Kimo exact channel selection ordinals 5;2
```

The row terminates with CRLF. This records exact channel selection, not
a claimed new recording, resampling or mixing step. It follows the
admitted PCM coding-history vocabulary in [EBU R098](https://tech.ebu.ch/docs/r/r098.pdf).
The producer/reference fields follow
[Tech 3285](https://tech.ebu.ch/docs/tech/tech3285.pdf); facilities remain responsible
for the identity allocation policy. Kimo does not manufacture [R099](https://tech.ebu.ch/docs/r/r099.pdf)
USID country/facility/recorder/time components or certify an externally
supplied reference as an R099 USID. Workflows that mandate a newly issued
material UMID should use their corresponding allocation process
([EBU R108](https://tech.ebu.ch/docs/r/r108.pdf)); this v0 profile is deliberately
not a replacement for it.

Without the opt-in object, the existing blank-identifier behavior remains
byte-exact and an identified source still refuses. The opt-in also refuses
sources without bext, non-PCM16/24 words, BWF v2+, nonappendable history,
oversize metadata, missing caller confirmations, and malformed input. It
does not infer or recompute programme loudness.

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

The selected payload is exact; BWF v0/v1 metadata is copied byte-for-byte
for the default blank-identifier profile, or explicitly derives a v0
identity with the time reference and source coding history preserved.
Other original ancillary metadata remains in the pinned original, and every source chunk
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

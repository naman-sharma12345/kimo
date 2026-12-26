# Time-aligned surround stem package

`export_surround_stems` prints selected named taps and an optional reference
master from the **same saved 48 kHz 5.1 surround graph**, in one render and one
atomic uncompressed TAR file. Extract with a TAR-compatible archive utility;
the WAVs are ordinary six-channel WAVEFORMATEXTENSIBLE or RF64 when necessary.

```json
{
  "path": "sound-post.tar",
  "buses": ["dialogue", "music", "effects"],
  "master_input": true,
  "include_master": true,
  "timeline_origin_samples": "172800000",
  "start_frame": 100,
  "end_frame": 220,
  "delivery": {"mode": "analyze"}
}
```

- The required selection is one or more **named submix IDs** or
  `master_input:true`. The `master_input` is the complete six-channel sum
  before the master stage/limiter/trim/normalization. Named submix taps contain
  their own ordered inserts, post-fader and per-channel gain, and stage mute,
  immediately before routing to the primary destination or post-fader sends.
- Taps are **32-bit IEEE float** with exact existing bus sample bits, not
  normalized or clipped independently. This preserves >unity intermediate
  levels, cancellation, and later mastering headroom. A detector-only tap
  can be explicitly included, but its manifest marks that it is **not
  audible**. Selecting nested taps and sends can double-count audio; these
  are not generally additive stems. The pre-master sum is the authoritative
  single signal entering master processing.
- `include_master` (default true) includes the normal final PCM24 master
  after authored master processing and optional output trim/verified measured
  delivery. Its PCM bytes are identical to equivalent
  `export_surround_master`. If the master isn't printable and the engineer
  needs float taps anyway, explicitly set `include_master:false`; master
  delivery settings are then rejected rather than silently ignored.
- Every member has the same exact frame-addressed 48 kHz range, including
  programme-state FIR, linked compressor/sidechain, and master limiter
  histories when needed. Crop is cut only after continuous state, not by
  restarting inserts. Speaker order FL FR FC LFE SL SR (5.1(side)).
- Every WAVE member includes a BWF-compatible `bext` version-0
  TimeReference equal to `timeline_origin_samples + start_sample`.
  Default origin is zero; `"172800000"` sets one hour on the 48 kHz
  programme timecode grid. Use a decimal string for large sample counts
  to avoid generic numeric-argument magnitude limits. The first sample
  must lie within one timecode day, with no automatic day wrap. This is
  a time reference, not a claimed wall-clock recording date or SMPTE
  UMID. The float taps use WAVE's IEEE float subtype, not a claim of
  conformance to the integer BWF exchange profile. See
  [EBU Tech 3285](https://tech.ebu.ch/publications/tech3285/) for time
  reference and [EBU Tech 3306 / ITU-R BS.2088](https://tech.ebu.ch/publications/tech3306)
  for RF64 structure.
- `manifest.json` describes member type, actual bus ID, detector-only and mute
  state, primary destination and send destinations/base gain/key counts, range, speaker order, encoding and
  master report. Generated `stem-01.wav`, etc. follow the requested bus
  selection order and never embed an authored bus ID as a filename.
  `master-input.wav` and `master.wav` identify the optional reference
  signals. Exact send automation curves remain in the saved project rather
  than being duplicated into large package metadata. The manifest labels
  taps rather than implying additive routing.
- Publication is one same-volume staged TAR rename or no-clobber hard link.
  A failed late master verification, short spool, encode/write error,
  cancellation, or invalid request does not replace a previous package.
  Existing completed output requires explicit `overwrite:true`.
  Bus tapes stream directly into the archive using bounded buffers; no
  additional duration-sized float copy or duplicate WAV stem files. The
  optional reference master uses one staged PCM24 file, streamed into TAR
  once and removed. Disk consumption includes bus spools and the archive,
  approximately 24 bytes per sample frame per float tap plus 18 per master.
  Set optional `max_archive_bytes` (decimal string for large sizes) to limit
  the complete TAR, including member headers, padding, manifest and end
  records; the exact published size is returned as `archive_bytes`.
  Before decoding, the engine checks the minimum final archive footprint
  against this cap and current caller-available disk bytes, where supported
  (POSIX statvfs, Windows GetDiskFreeSpaceExW). Actual archive records are
  checked during writes and the completed byte count is verified. Additional
  DSP spools may still need disk space; disk exhaustion fails closed. This
  output cap is not a project disk quota.

Validation: `surround_stems_stdio.py` independently parses TAR/WAVE chunks
and BWF time-reference, decodes every actual file with FFmpeg, checks
unclipped float, detector-only key, linked compression, compensated FIR,
sends and master PCM equality and exact cropped bytes. A late failed
master delivery and clipping do not replace a previous package.
The RF64 header/size path also has fixed-size independent unit tests.

To bring a package back into a Kimo timeline with actual sample-reference
alignment, see [strict stem package reimport](SURROUND_STEM_IMPORT.md).

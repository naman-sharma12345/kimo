# Verified edited native AAF picture/stereo return (W42)

A real standard external Edit Protocol AAF return from the currently open,
previously admitted reviewed native 25fps picture + independent 48kHz stereo
PCM project. It does not bake color, silently substitute source files, or
write a private representation pretending to be editable AAF. This narrow
cut-only profile extends [verified foreign AAF admission](verified-foreign-aaf-av-edit.md).

## Use

Use the original inert AAF asset and both native linked track IDs returned by
`ingest_verified_foreign_aaf_av_edit`. Perform exact native linked moves,
trims, slips, and cuts. Inspect the resulting linked record/sample clock. Call
`export_verified_edited_aaf_av` with this explicit range and new timecode:

```json
{
  "original_aaf_asset_id": "<inert original AAF asset ID>",
  "picture_track_id": "<actual picture track ID>",
  "sound_track_id": "<actual stereo sound track ID>",
  "record_start_frame": 8,
  "frame_count": 10,
  "composition_timecode_start_frames": 250123,
  "composition_name": "Reviewed editorial return",
  "dest_dir": "/external/new-return-package",
  "max_work_mib": 768
}
```

The output directory must not already exist. The record range is half-open on
the native project 25/1 frame lattice; the new composition's non-drop timecode
is a separately explicit 25fps label. Source sound start samples stay on their
own 48kHz grid and need not align to picture source frames. Paired internal,
leading and terminal Filler components are explicit when the selected record
range contains gaps.

The complete portable package contains:

- `edited-return.aaf`: actual new standard CompositionMob with a fresh UMID,
  new Kimo author Identification generation, picture/sound physical track
  identities, paired SourceClip and Filler components and non-drop Timecode.
  The original used MasterMob, file SourceMob IDs, native slots, complete
  descriptors, source extents, source Timecodes, dictionaries and prior
  author history are retained; only exact file descriptor NetworkLocator
  URLs are edited. Unused source Mobs are not falsely referenced.
- `media/<full SHA256>-<full physical FileMobID>.<native extension>` for
  every original reviewed source, including ones outside the returned cut.
  Equal bytes with different FileMob identities retain distinct physical
  filenames and complete copies. Each original actual source is fully
  hash-checked; no locator is inferred or searched.
- `original-review.aaf`: untouched byte-identical original reviewed AAF.
- `manifest.json`: original graph/complete byte receipt, new output AAF
  SHA256, actual selected group/clip identities, exact record intervals,
  picture source frames, independent audio source samples, physical file
  and master identities, relative paths, source timecodes and role labels.

The actual newly written CFB is reopened with strict standard property and
source graph validation before publication. Source reads and verification are
bounded and hash-checked even for same-stat source changes. The package is
published atomically without replacing an existing or competing destination
on supported Linux/Windows filesystems. Neither current project nor original
source files are modified.

## Explicit limits

This is a detached exact edit interchange path, not a render or AAF export
for arbitrary timelines. It admits only the W41 reviewed standard external
native 25fps High422 10-bit BT.709 source + independent stereo PCM24 FL/FR
48kHz profile. No non-native retime, J/L unpaired duration, active native
source-handle dissolve or managed sound crossfade, effects, grade, transform,
mixer, mastering, active clip/group/timeline grades, live expression scripts,
authored labels/annotations, hidden source visibility or unrelated
visible/audible content is dropped. Track mute is audio-only, so even a
muted extra picture layer is rejected. Only empty tracks and the exact
transparent/silent record extent carrier may accompany the selected linked
picture and sound. Unsupported edits fail closed. Standard source
timecodes remain labels, not fabricated BWF capture references. 
Original reviewed AAF templates up to 8 MiB are admitted and emitted
documents are bounded by the existing 32 MiB standard profile. The
return-only source object parser refuses unsupported weak sets, opaque
stream/property stored forms, and unrepresentable property/index framing
rather than normalize unknown metadata. Each source is bound by the W41
profile's original full byte extent; complete package copying is also
limited by the requested 512–2048 MiB work budget, 768 MiB default. No
unlimited source-duration, effects or arbitrary AAF variant claim.

## Independent proof

`tools/validation/verified_edited_aaf_return_stock.py` authors actual
foreign AAF using pyaaf2, actual licensed CC0 stock converted to reviewed
native 10-bit AVC, and non-musical independent deterministic PCM24 recorder
signals. It makes native link moves, slips and trims, compares every complete
native Float32 RGBA bit and PCM sample to independent FFmpeg and SDK-based
oracles, traverses the returned actual standard graph, reserializes a
fresh standard AAF through pyaaf2, relocates the complete output, and
re-admits the independently written file. It also verifies a pruned source
subset, byte-identical files with different physical Mob IDs, unsupported
processing/transitions, stale original files and competing destination
publication. Proof source itself does not certify an unbuilt executable.

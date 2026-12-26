# Exact native surround stem return-to-project

`inspect_surround_stems {path:"sound-post.tar"}` reads a Kimo
`kimo_surround_stems_v1` TAR, checks every declared WAVE/RF64 header and
actual BWF-compatible TimeReference, and reports exact sample extent,
member type (post-fader, pre-master or final master), tap labels and
original programme origin. This is a header/inventory inspection, not
a claim that unselected audio payloads are finite or authentic.

```json
{
  "path": "sound-post.tar",
  "members": ["stem-01.wav", "master.wav"],
  "place_tracks": true,
  "project_origin_samples": "172800000",
  "max_import_bytes": "10000000000"
}
```

`import_surround_stems` copies only **explicitly selected files** as normal
durable 48 kHz six-channel media assets. Their original float32 or PCM24
WAV/RF64 bytes and time-reference chunk are unchanged. Selected float PCM
is checked for finiteness but levels above unity remain intact. A full
SHA256 is returned for each extracted WAV, not a hash of a stereo proxy.
By default it also places each file as a separate audio-only **muted**
track, sample aligned from that actual TimeReference minus the destination
programme origin. If omitted, the destination origin is the original
package origin (actual reference minus manifest start_sample). Decimal
strings avoid generic numeric argument magnitude limits for timecode.
Negative placement or out-of-limit timeline length is refused. Asset-only
mode `place_tracks:false` does not create timeline tracks.

A stem tap may feed another tap, represent a nonaudible detector key,
or already include the complete master. It is **not safe to unmute and
sum every import**. The saved surround graph is unchanged, and imported
tracks start muted. The response includes a suggested `native_5_1`
route per placed track. Author the intended routes and unmute only the
desired track(s); use native surround print for all six original channels.
Ordinary stereo preview/export remains the legacy stereo workflow.
Placements can extend programme duration, even on muted tracks.
The returned `timeline_start_sample` and `timeline_end_sample` are the
exact 48 kHz half-open interval, independent of destination picture fps.

## Boundaries and transactional behavior

- Strict **Kimo v1 package layout**, not general-purpose TAR extraction,
  arbitrary ZIP/PAX/sparse/link handling, or a generic external BWF
  conform. Reads ordinary GNU TAR records with header checksum and
  checked block offsets, exactly two end records, at most 19 known
  regular members, unique allowlisted filenames, and at most 1 MiB
  manifest. Unknown files, path traversal, symlink/hardlink/device
  entries, duplicate members, truncated records, undeclared members,
  incompatible WAVE format, or inconsistent RF64/BWF/sample counts
  are refused. A forged manifest alone cannot move the clips:
  each actual WAV time-reference and sample count must agree.
- Fixed-size header reads and bounded block-streaming copy preserve
  exact f32 bits (including finite overs). No duration-sized sample
  decoding or stereo conversion. Optional `max_import_bytes` bounds
  all selected extracted WAV bytes, with available filesystem-space
  preflight. The limit controls output copies; no new project disk quota.
- Unique private directory in the engine's durable project/environment
  asset store, files created exclusively; never an archive-provided
  destination. The entire proposed project is checked, then all
  selected assets copied and validated, then the project edit is
  published. Error or cancellation before commit removes the partial
  private bundle. No previously registered asset is overwritten.
  One undo/redo entry restores the project references; successful asset
  files remain available for redo, as with the normal media asset store.
- Existing asset/clip/track fields represent the result; no new saved
  project reader schema is needed solely for this import. The format is
  not cryptographically authenticated, and inspection does not examine
  unselected samples. Selected-file SHA256 describes the exact imported
  WAV, not an assertion of source authenticity.

Proof: actual native 5.1 export with unclipped intermediate float levels,
archive/header time-reference validation and byte-identical WAV/PCM
extraction, reimported sample-accurate native print, destination origin
override, muted default, undo/redo/save/load, and rejection of traversal,
forged time-reference, nonfinite selected second member, and size-cap
violations without a partial project edit.

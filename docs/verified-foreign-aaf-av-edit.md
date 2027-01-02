# Verified foreign AAF picture and linked stereo reconform (W41)

This is a strict, reviewed external source picture and sound reconform, not
a replacement for every AAF variant. It is intentionally separate from
the permissive legacy `import_aaf` and embedded/linked sound-post AAF
profiles. The source file may be authored in other software; no Kimo-only
metadata is required. It creates a fresh portable editable project and
does not replace the current open project.

## Admission contract

- Actual little-endian standard AAF Edit Protocol, bounded CFB/strong-set
  parser, maximum 32 MiB input. Exact consumed local property
  identifiers and types are checked against their standard AUIDs in the
  actual MetaDictionary; contradictory/duplicate identities, unknown
  features, malformed object/ref graphs, references to an embedded or
  nonterminal source, or unsupported physical clock declarations refuse.
- One actual standard top-level CompositionMob, one non-drop 25/1
  Timecode track, one flat native picture Sequence at 25/1 and one
  stereo sound Sequence at 48000/1. SourceClip/Filler component boundaries
  must exactly pair at 1920 native sound samples per record frame. No
  transition, selector, retime, nested sequence, automation, operation
  group or missing counterpart approximated. Leading, internal and
  terminal paired filler preserve transparent picture/silent sound; a
  muted invisible extent carrier retains terminal record extent and is
  explicitly not a source clip.
- Each actual standard MasterMob has one whole-file native slot, refers
  through an explicit SourceClip to an independently declared file
  SourceMob slot, with native source duration and separate non-drop
  source Timecode. File source terminal SourceClip must have null
  reference and zero origin (no tape/external source chain for the first
  profile). All actual Mobs and files must be referenced and uniquely
  identified, and every extant source extent must bound the actual edit
  handle. Audio source start may be an exact native sample that is not a
  picture-frame boundary. AAF source timecodes are label evidence, not
  recreated BWF recording sample references.
- Picture source: actual silent local H.264 High 4:2:2 MOV/MP4, 10-bit
  native little-endian planar 4:2:2, BT.709 limited-range left/co-sited
  chroma, square pixels, progressive, common exact even source/canvas
  dimensions within 4096×2160. The actual standard CDCIDescriptor must
  match the explicit compression/range/chroma/gamut/transfer/native
  raster declaration. Each source has 3–4096 complete original frames,
  and its complete decoded native PTS inventory must be the exact
  regular 25/1 lattice, including exclusive final extent. Existing
  managed native high-bit Float32 source decoding is reused; no
  RGBA8/RGBA16 intermediary, no implicit fit or repaired/synthesized
  frames. The special regular source flag can only be admitted by this
  reviewed AAF registry; ordinary irregular VFR enrollment is unchanged.
- Sound source: independently reviewed actual PCM24 stereo WAV at
  exactly locked 48kHz. AAF native PCMDescriptor, block alignment,
  numeric sample length and file/source label duration must agree with
  actual source. Caller explicitly reviews FL/FR channel order. Sound
  retains the existing normal linked stereo processing path; no
  incompatible separate native_pcm_clock certificate attached.
- At most 16 physical source files (each bounded to 256 MiB, sound 64
  MiB), 1024 paired rows and a bounded 25fps day-sized record extent.
  Caller supplies conservative max_work_mib 384–2048, default 768.
  Source byte budget includes metadata/processing headroom. It does
  not imply all combinations of bounds or long production files fit
  into ordinary laptop memory.

## Commands

First call `inspect_verified_foreign_aaf_av_edit` with the absolute
source AAF path and its independently reviewed complete SHA-256. It
returns the actual standard composition, exact required file MobID/slot
source binding keys, declared roles and cut/filler coordinates, without
opening any opaque NetworkLocator or external source media and without
changing the open project. After reviewing the actual media files and
content hashes, use `ingest_verified_foreign_aaf_av_edit`:

```json
{
  "source_aaf": "C:/reviewed/editorial.aaf",
  "source_aaf_sha256": "<reviewed complete SHA-256>",
  "sources": [
    {
      "file_mob_id": "<actual 64 lowercase hex characters, AAF storage byte order>",
      "file_slot_id": 5,
      "path": "C:/reviewed/actual-picture.mp4",
      "sha256": "<reviewed complete source SHA-256>",
      "role": "bt709_native_high422_10bit"
    },
    {
      "file_mob_id": "<actual independent sound file MobID hex>",
      "file_slot_id": 5,
      "path": "C:/reviewed/actual-sound.wav",
      "sha256": "<reviewed complete source SHA-256>",
      "role": "stereo_FL_FR"
    }
  ],
  "record_start_frame": 7,
  "dest_dir": "C:/reviewed/portable-reconform",
  "max_work_mib": 768
}
```

Source bindings match actual **file** SourceMobID and slot, never
MasterMob display name, NetworkLocator URL or nearby-file heuristics.
The standard AAF NetworkLocator remains an opaque provenance label:
it is never opened. Duplicate or nonexistent workstation URL strings
do not prevent explicit, independently verified source binding. Missing
or duplicate mapping, mismatch in roles, path aliases or actual content
identity are refused. Actual original source leaf is regular,
nofollow/nonblocking and bounded; complete immutable reviewed AAF and
source media are copied into a private stage, actual media validation
runs on exact copies, and original full identities are rechecked before
atomic create-only publication. No source writes or transcoding.

The detached destination contains:

- `source.aaf`: actual byte-identical reviewed original CFB document,
  pinned as an **inert** provenance asset, not playable media.
- `media/source-*.mp4/.mov/.wav`: all original source files byte
  identical and independently content pinned (no derived hidden proxy).
- `project.kimo`: conditional schema38, exact native media and linked
  picture/sound edits; original AAF and mapped native source registry
  retain actual original graph digest, file MobID/slot and source clocks.
  The project record offset is independently caller-declared and does not
  adjust original AAF timecode labels.
- `manifest.json`: original document/source SHA-256, actual standard
  graph/slot/timecode evidence, native picture ordinal hashes and
  clocks, exact paired source/record intervals and generated stable
  media/linked clip identity mapping.

The detached project can be moved, reloaded and edited with existing
supported atomic linked A/V controls. Generic verified media collection
and exact original relink retain the original AAF document and every
mapped source (including unplaced sources), not just visible clips.
Clip-only import, differing-registry merge, deleting provenance pins
or generic locator interchange that would detach the source identity
refuses. Actual explicit audio-post print has its existing sound-only
contract. Older ordinary projects retain their previous schema/wire;
older readers refuse schema38 instead of guessing at the interpretation.

On actual linked audio/direct analysis/mixer/range consumption, only
explicitly registered AAF stereo sources use the guarded immutable
private WAV copy. Original AAF and full WAV pin are checked around
the decoder; the existing strict decoder receives only the exact
private snapshot, including partial normal range mix/mux. This avoids
the transient same-size live-path decoy race without changing unrelated
audio workflows or broadening native PCM certification. Master gain,
limiter or later authored creative processing is not asserted
bit-identical to the source recording.

## Independent evidence

`tools/validation/verified_foreign_aaf_av_stock.py` uses actual
independently authored pyaaf2 1.7.1 (MIT, already verified local SDK),
actual two CC0 stock source AVC derivatives (not asserted camera
10-bit acquisition), separately authored stereo integer technical
PCM24 signals (no music), exact actual source native code and PTS
inventory and full FLOAT32 oracle from independent NumPy/OpenEXR.
It exercises paired filler, distinct source and record timecodes,
sample-offset linked audio, repeated/unique source cuts, complete
linked trim/undo/reload/relocated and collected-open replay, exact
native media/AAF source pins, real malformed foreign CFB graphs and
contradictory standard MetaDictionary identity/type, and the consumed
source decoy race. Actual native audio/mixer and partial PCM24 movie
payload are independently compared rather than inferred from tool
success. Native unit fixtures under `tests/data` are independently
authored AAF metadata-only files and require no SDK at runtime.

This is not arbitrary foreign AAF/Avid/Premiere format certification,
compound/tape/sequence nesting, alternate frame or audio rates,
multichannel or embedded media, transitions, omitted effects/gain or
an automatic camera/display transform.

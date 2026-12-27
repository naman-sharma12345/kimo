# Location-recorder BWF inspection and exact source trim

`inspect_bwf_recording` independently reads a native recorder WAVE or RF64
and reports actual metadata and file/payload SHA256, without changing the
project. The authoritative format is interleaved integer PCM24, 1–8
channels, 48 or 96 kHz, a size-consistent native WAVE header and BWF bext
v0–2. No audio remapping or inference from filename or channel count.
Where the recorder supplies iXML TRACK_LIST, the physical interleave
index is checked against actual channel count; the independent recorder
channel number and human NAME/FUNCTION values remain distinct.

`trim_bwf_recording` creates a new verified BWF from an explicitly reviewed
full-file SHA256 and a half-open native `start_sample` / `sample_frames`
range (decimal strings accepted). It copies exact PCM words without
resampling, channel conversion, zero-fill or truncation. The new first
sample's authoritative BWF time reference is old reference + native
start sample. Corresponding present iXML SPEED and BEXT clock words
are advanced with exact 32-bit carry; conflicting redundant fields are
refused, not favored over authoritative fmt/bext. Crossing the time-of-day
origin's midnight on the new start refuses instead of wrapping.

The narrow semantic iXML transport profile includes explicit full
TRACK_LIST, recognized simple recorder/take fields, consistent SPEED
fields, limited recorder USER fields and the supported BEXT mirror
subset. Parsed UTF-8 XML metadata values are retained, not the lexical
serialization, indentation, or raw XML bytes. It does not synthesize
missing names, timecode rates, recorder identities or inferred speaker
mapping. Plain BWF without iXML stays plain BWF.

A derived file is not the original physical recording. Source FILE_UID
is not reused; the HISTORY object identifies the actual immediate
parent name and UID when present. New file UID and BWF originator
reference may be explicitly allocated by the caller; otherwise absent
or cleared. Source UMID is cleared, BWF v2 stale loudness measurements
marked unavailable (7FFF), and supported redundant iXML LOUDNESS object
removed. Original recorder, original date/time provenance and encoding
history remain; no new encoding or invented recording time. Layout
padding chunks (JUNK/PAD) are omitted; actual source format and optional
PCM fact count are preserved/updated. The source report retains original
metadata before any derivation.

Unknown RIFF chunks and unsupported iXML fields (including FILE_SET,
SYNC_POINT_LIST, unknown vendor extensions, opaque BEXT extensions,
XML attributes/namespaces, pull-up/down and non-native timestamp clocks)
are outside this trim profile. They refuse transport rather than silently
discard or mis-time source data. Invalid or ambiguous structure refuses
inspection as well. The command reports why a structurally inspected
recording is not trim-eligible. Bounds are one native sample-reference day,
1,024 chunks, 16 MiB metadata, 1 MiB iXML and a bounded XML node/tree count;
extended RF64 size tables are not accepted.

Exact selected native PCM is hashed in the same whole-source pass as its
reviewed file SHA256 and rehashed during copy. The staged output is reopened
and verified for header/metadata/native count/payload identity; source and
output both receive a complete second file identity check. Only then is a
fresh destination atomically published. Existing destinations are never
replaced.

Specification references: [EBU Tech 3285](https://tech.ebu.ch/publications/tech3285/)
(BWF fields and v2 absent loudness sentinel), [Gallery iXML object reference](https://www.gallery.co.uk/ixml/object_Details.html)
(SPEED, HISTORY, TRACK_LIST, FILE_UID and BEXT semantics).
This is a deliberately narrow production recording subset, not a claim
to implement every recorder's metadata extension or certify recorder sync.

Use `KIMO_BIN=/path/to/kimo-mcp python3 tests/production_bwf_stdio.py` for
an independent RIFF/RF64/native PCM and XML oracle, FFmpeg-decoded samples,
96 kHz high-word timestamp carry, 48 kHz mono odd pad, UID/UMID/loudness
handling, second-generation source lineage and malformed/identity refusal.

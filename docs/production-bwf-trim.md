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

## Expand reviewed field-recorder channels into editable sound lanes

`expand_production_bwf_channels` creates a new portable sound-post package
from one reviewed interleaved native PCM24 BWF/RF64 with 2–8 physical
channels, 48 or 96 kHz, and a complete actual iXML TRACK_LIST. The caller
selects physical columns **and** their declared recorder channel numbers;
these are independently checked (recorder channel 9 need not be physical
column 9). No Mix/ISO, dialogue, microphone or speaker role is invented.
For example, with a source whose actual physical column 3 is recorder
channel 9 and whose BWF date and native reference match the reviewed anchor:

```json
{
  "source_path": "/recordings/take.wav",
  "expected_sha256": "<reviewed full file SHA256>",
  "dest_dir": "/post/scene42-take7",
  "channels": [{"interleave_index":3,"recorder_channel_index":9}],
  "start_sample": 301,
  "sample_frames": 11438,
  "handle_before": 129,
  "handle_after": 130,
  "record_day": "2026-12-27",
  "record_zero_bwf_sample": "4294967509",
  "picture_rate_num": 25,
  "picture_rate_den": 1
}
```

Native source samples remain native; there is no remux through a lossy
codec or resampling into the extracted WAVs. The exact complete source
file is preserved as `original.wav`. `media/channel-NN.wav` files contain
only the chosen physical columns, including the explicit real source
handles. Each mono file has physical interleave index 1, the actual original
recorder channel number, original NAME/FUNCTION, immediate-parent filename
and UID, adjusted BWF reference, and appropriate native PCM fact count. A
new file UID or originator reference is retained only when explicitly
provided and distinct. Derived UMID and stale loudness are not reused;
truthful mono extraction is appended to coding history. The manifest keeps
complete original metadata/hashes and each native selected PCM and file
hash. The exact raw bytes, rather than XML lexical formatting, are the
sample-identity oracle.

`sound.kimo` contains relative full-pinned editable mono lanes and explicit
schema-24 native sample-clock certificates. The selected native sample's
BWF reference minus the reviewed record-zero anchor must be nonnegative
and exactly representable on the 48,000 Hz edit clock. At native 96 kHz,
selected duration and record placement must each map to integer 48 kHz
samples; individual native source-in and extraction handles may be odd.
The certified 96→48 playback filter requires at least 128 actual source
samples on both sides; no guessed boundary padding. The supplied record
day must equal the actual BWF origination day, and ranges across midnight
refuse. The explicit anchor and existing BWF metadata are not a measurement
of camera exposure/genlock, LTC drift or automatic lip sync.

All mic tracks start **muted** to prevent accidentally summing the live mix
with isolated microphones. Solo one for audition, or explicitly unmute
only the microphones wanted in your edit. Source trims within retained
handles use the native phase certificate. Native embedded PCM AAF sound
handoff transports these original selected bytes and valid fact counts;
contradictory fact counts refuse. The separately reviewed native multicam
assembly profile may import the extracted **48 kHz** mono WAVs as pinned
raw originals using explicit native recorder sample anchors. This is not a
nested native-phase certificate and does not make 96 kHz eligible for that
profile.

The package is create-only/atomic and never modifies the active project or
an existing destination. Input is limited to 256 MiB, total package to
512 MiB, extracted handle span to 120 seconds per lane, and record extent
to 300 seconds, subject to normal session resource guards. Unsupported
metadata, source changes or insufficient real handles refuse. No source
is trusted merely by filename, size or mtime; the source and all derived
WAVs are fully verified before publication. Relocation requires the entire
package; its editable lanes do not depend on the original recorder file
remaining online.

`KIMO_BIN=/path/to/kimo-mcp python3 tests/production_channel_expansion_stdio.py`
uses independently authored shuffled-channel RF64 and RIFF originals,
explicit odd native 96 kHz phase, original 24-bit words, BWF/iXML timestamp
carry, independent FIR and FFmpeg decoders, offline relocation, AAF return
and native 48 kHz multicam fixed sound. It also checks strict source,
channel, metadata, placement, occupied-output and fact-count refusals.

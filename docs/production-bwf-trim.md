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

## Conform an edited dialogue guide to original alternate recorder channels

`conform_production_sound_guide` is a sound-editor turnover, not source
separation or another continuous-take expansion. Start with an explicitly
selected top-level audio-only guide lane containing straight editorial cuts
from **reviewed original mono BWFs**. Pin each guide asset, then bind that
asset to the original polyphonic location BWF and its actual physical guide
column. For every take, explicitly indicate the corresponding recorder
channel number and the alternate channels to recover. For example:

```json
{
  "guide_track_id": "track3",
  "dest_dir": "/post/scene42-dialogue-turnover",
  "handle_before": 129,
  "handle_after": 130,
  "takes": [
    {
      "guide_asset_id": "asset1",
      "expected_guide_sha256": "<complete reviewed guide SHA256, matching its pin>",
      "source_path": "/location/take7.wav",
      "expected_source_sha256": "<complete reviewed original poly BWF SHA256>",
      "guide_source_start_native_sample": 502,
      "guide_interleave_index": 1,
      "guide_recorder_channel_index": 2,
      "channels": [
        {"lane":"Boom","interleave_index":3,"recorder_channel_index":9},
        {"lane":"Radio","interleave_index":4,"recorder_channel_index":6}
      ]
    }
  ]
}
```

Each binding must have a distinct, explicitly reviewed full-file SHA256 for
both guide and original. The guide is a native PCM24 mono RIFF BWF; the
original is native PCM24 polyphonic BWF or RF64. Both must carry complete
actual iXML track maps and match native rate (48 or 96 kHz), actual recorder
date and BWF sample-reference offset, actual recorder channel identity and
NAME/FUNCTION. A present guide iXML parent UID must name the actual source
UID; contradictory or duplicated declared file identities refuse. **Every
native word of the entire guide** is compared against the named original
physical column at the supplied native source offset, even beyond the used
editorial cuts. Similar filenames, date labels, or matching envelopes are
not proof of source identity. No microphone match or clock correction is
inferred. A guide rendered with gain or a source-rate conversion is outside
this profile.

Takes can have different physical channel positions, recorder channel
numbers and native rates. Explicit lane labels assign the desired alternate
channels to the same sound-editor tracks across takes; the exact ordered
lane list must match for every take. The original guide column itself is
not an alternate. Native 96 kHz guide clips must already have the current
content-bound native PCM clock certificate; exact 48 kHz plain PCM edits
can be read without it. All selected 96 kHz guide clips and recovered
alternate source ranges require real 128-native-sample FIR support on each
side. Additional requested handles must exist in the original. Native odd
source sample positions are preserved, never rounded to a 48 kHz source
address.

The output is a new `sound.kimo` with the **actual guide edit's 48 kHz record
sample positions and durations**, including leading/internal gaps, repeated
source addresses and reordered cuts. The source BWF time-of-day reference
validates the guide-to-original correspondence; it does not overwrite the
editor's record positions. A take's alternate files cover the contiguous
union of all requested original native edit ranges and real handles; the
separate ordinary editable clips point into that union. Source metadata,
including actual recorder name/function, day, adjusted native BWF reference
and immediate parent UID, is transported by the same verified channel
extraction routine described above. New file identities are absent rather
than invented; no original UMID or stale loudness is reused. `takes/` also
contains the complete byte-exact original recorder and editorial guide
files, and `matchback-map.json` describes the original/derived native sample
addresses for every old guide clip and each new alternate edit. All new
project media paths are relative and full-pinned; tracks start muted and
can be soloed or explicitly selected for sound post and native embedded AAF
turnover. The active guide/picture project is never modified or replaced.
The blank sound canvas inherits the current project picture rate/dimensions,
but the sound extent is the selected guide lane's end, not automatic padding
to an unrelated picture end.

Bounded initial profile: up to eight distinct reviewed take/guide pairs,
64 non-overlapping straight guide cuts and eight explicitly named alternate
lanes, 120 seconds per guide and per take's extracted union, 300 seconds
record extent, 256 MiB per original, 64 MiB per guide and 512 MiB total
admitted package bytes including all metadata. Native sample and other
session limits also apply. No clip mute, gain, fades, split audio offsets,
transition, retiming, nested/multicam guide, guide mixer processing or
unresolved linked guide control. Unsupported/ambiguous metadata, wrong
sample mapping, stale full pin, off-grid edit, overlapping cuts, absent
handles or an occupied destination refuse without changing the source
project or prior output. Publication verifies staged native WAVs, complete
source bytes and the reopened editable project before atomic create-only
rename.

Run the independent mixed-rate proof with:

```
KIMO_BIN=/path/to/kimo-mcp python3 tests/production_guide_matchback_stdio.py
```

It authors actual distinct 96/48 kHz guide and original polyphonic recordings
from deterministic nonmusical PCM, with different physical/recorder maps,
checks a five-cut repeated/reordered dialogue edit, exact native handles and
BWF/iXML provenance, offset/word/clock refusals, independently filtered
solo/crop/mix samples, and actual offline embedded AAF return. Set
`KIMO_VERIFY_PYAAF2=1` with MIT pyaaf2 installed for a second independent AAF
interoperability oracle. These measured original source and edit contracts
are not a general claim of automatic dialogue synchronization or recovery.

## Discrete native production-sound bed print

`export_native_sound_bed_package` prints the **same edited sample range** to
three distinct 48 kHz BWFs: stereo, 5.1(side), and 7.1. The caller assigns
each microphone to named speakers separately in each deliverable. This is not
a stereo upmix, a stereo fold-down, a replacement for the existing surround
mix graph, a loudness pass, an object-based mix, or an Atmos encoder.

For example, for one boom track, straight to the center in both surround
prints and evenly split in stereo (the stereo split is the author's choice,
not an inferred pan law):

```json
{
  "dest_dir": "C:/prints/dialogue-v1",
  "record_start_sample": 48000,
  "sample_frames": 96000,
  "record_zero_bwf_time_reference": "172800000",
  "encoding": "pcm24",
  "routes": [{
    "track_id": "track1",
    "stereo":     {"FL":0.5,"FR":0.5},
    "surround51": {"FL":0,"FR":0,"FC":1,"LFE":0,"SL":0,"SR":0},
    "surround71": {"FL":0,"FR":0,"FC":1,"LFE":0,"BL":0,"BR":0,"SL":0,"SR":0}
  }]
}
```

Supply the actual track IDs. Unmute the selected alternate tracks after
opening a guide-matchback package; do not solo them. Only selected tracks
contribute. Each must have 1–64 nonoverlapping top-level straight mono PCM24
edits with a full original pin and enabled `set_native_pcm_clock`; clip/strip
processing, playback changes, fades, level/pan automation, multicam control,
links, muted inputs, a saved surround graph, active solo, or master processing
are refused, not ignored. Timeline gaps print as exact digital silence. There
is no mandatory 48k proxy: 48 kHz native samples are read at unity; a 96 kHz
source uses the absolute native center (including odd phases) and the 257-tap
centered Kaiser reconstruction. Every touched center must have all its actual
source taps: leave 128 native samples of handles on either side, even across
edit and output crop boundaries. There is no zero-extension at a missing take
edge in this delivery profile. The 48k bed clock does not change the media.

Every route names every speaker, explicitly including zeros. Signed linear
coefficients range from -16 to 16. Tracks are summed in ascending track-ID
order in f64; all three layouts consume the same scalar before any output
cast. FLOAT32 retains over-unity program values with measured sample peaks.
PCM24 refuses signal outside [-1, 8388607/8388608] instead of saturating;
otherwise it rounds once to nearest, ties away from zero, without dither. No
gain normalization, limiter, LFE crossover, noise shaping or measured true
peak is implied.

The BWF sample time reference is the supplied record-zero reference plus the
start sample. Both clock positions accept integers or exact unsigned decimal
strings (use text for large time origins above the session numeric limit). The complete range must fit in one 48 kHz day. All outputs are
new RIFF WAVEFORMATEXTENSIBLE files (masks `0x3`, `0x60f`, `0x63f`; the
7.1 order is FL FR FC LFE BL BR SL SR). They are reopened before publication:
`manifest.json` records original/input SHA, native clocks and FIR support
intervals, exact edit/route map, sample peaks/over-unity counts, and header,
entire-file and raw sample SHA-256 per deliverable. Output changes neither
the edit nor the old mixer, and publication refuses an existing destination.

This is a bounded production-sound **cue** printer, not a feature-length
streaming dub stage: 1–16 tracks, 120 seconds maximum per print, at most
192 MiB of unique native sources and 320 million source-word reads per job,
with lower active session budgets respected. It uses blockwise output and
single-pass shared FIR evaluation, with memory bounded by admitted physical
source data plus one render block. Use exact contiguous crops for longer
eligible takes. Windows/Linux create-only directory publication.

### Opt-in discrete sample faders and independent microphone handoffs

The default `clip_envelopes: "unity_only"` retains the original strict
unity-only printer. To print deliberately edited microphone levels, pass
`clip_envelopes: "native_sample_v1"` with the same exact bed arguments.
Author on eligible standalone native clips with ordinary public commands:

* `set_audio`: finite linear clip gain from 0 to 4; independent
  `fade_in`/`fade_out` durations, with "linear", "equal_power" or "smooth"
  edge shapes.
* `set_audio_volume_key`: no more than 512 exact 48 kHz clip-local positions,
  finite gain 0..4 and "linear" or "hold" interpolation only. As in the
  regular property model, base applies with no keys; otherwise the first
  and last authored values extend to either side of the keys and a hold
  switches exactly at the next key.

The certified scalar native mono source is evaluated unchanged on its
48/96 kHz clock, then multiplied by the clip volume and the two edge
weights before the existing explicit signed speaker matrix and f64 sum.
There is no intermediate stereo pan or f32 rounding. Fade progress is
based on exact integer clip-local ticks. Incoming weight uses elapsed
ticks plus the retained in-offset; outgoing weight uses duration minus
elapsed ticks plus the retained out-offset (half-open clip convention).
Splits retain signed keys and offsets and are therefore sample-identical,
including splitting within an existing fade or a key segment. Output
crops never restart a fade. Intentional source trim or authored fade
changes are new edits, not guaranteed to preserve the old envelope.

For a microphone handoff, place outgoing and incoming audio on two
independent eligible ISO tracks, overlap their actual record extents,
author a complementary outgoing and incoming fade, and route both into
the desired speaker(s). A linear complementary transition retains
same-phase equal signals without a gain bump; equal-power weights retain
the sum of squared separate contributions for equal-level signals.
Actual sum level can still vary with signal correlation or source level.
There is no inferred correlation, gain matching, phase alignment, or
loudness certification. Explicit gain rides may combine with both edges.
Same-track overlap, J/L extensions, paired typed legacy overlap laws,
pan/duck gain, non-linear key easing, handles, expressions, other clip
processing and saved surround graphs are outside this profile and refuse.

Local envelope times must be within ±120 seconds on the 48 kHz lattice.
A fixed tiny (<1e-7 sample) representational tolerance admits floating
seconds generated by exact native split edits, not actual sub-sample
keys. The optional `kimo.native-production-bed.2` sidecar records every
integer local key, fade duration, retained offset, law and source pin;
the default v1 manifest and audio bytes remain unchanged. The same
atomic create-only/reopened file SHA and strict overload gates apply.
No new persisted project fields or changes to the legacy audio mixer.

Independent native proof:
`KIMO_BIN=/path/to/kimo-mcp python3 tests/native_sound_envelope_stdio.py`.
It exercises genuine mixed 48/96 kHz guide-derived ISO clips, exact
edits and native speaker print, coherent 96 kHz odd-phase linear
handoff, orthogonal 48 kHz equal-power handoff, explicit silent/difference
speaker routes, split/crop/save/reopen, source staleness and overload.

### Independently verify the delivered three-layout bed package

`inspect_native_sound_bed_package` is a separate **read-only** delivery QC.
It needs the caller-reviewed complete SHA-256 of an actual package's
`manifest.json`, rather than trusting a cached file stamp or its own
self-reported sample peaks. It admits native bed manifest v1 (unity-only)
and v2 (authored sample envelope) with their exact canonical
`stereo.wav`, `surround51.wav`, and `surround71.wav` members. Read-only
example:

```json
{
  "directory":"C:/prints/dialogue-v1",
  "expected_manifest_sha256":"<reviewed 64 lower-case hex digits>",
  "requirements":[
    {"layout":"surround71","max_true_peak_dbtp":-1,
     "required_silent":["LFE"],"required_signal":["FL","FR","FC"]}
  ]
}
```

The actual RIFF bytes, WAVEFORMATEXTENSIBLE sample representation/valid
bits/byte rate/mask, BWF sample-time reference, FLOAT32 fact sample count,
header SHA, complete file SHA and raw sample SHA are independently
checked. Renamed, truncated, padded, substituted, nonfinite, or
contradictory members refuse even with a freshly reviewed manifest SHA.
The stored sample-absolute peaks and over-unity counts must agree
exactly with a second native decode of every actual word. The output
reports real per-speaker mean/DC, RMS, sample peaks, digital zero/silence,
over-unity counts, PCM24 rails (not a clipping diagnosis), and all named
centered correlations: one stereo, fifteen 5.1(side), twenty-eight 7.1
pairs. Constant or silent channel correlations are undefined/null.

Estimated true peaks use the existing ITU-R BS.1770 Annex 2 example
four-phase 12-tap polyphase reconstruction at 48 kHz, including original
sample peaks and eleven zero-padded trailing input ticks. Every declared
speaker is metered including LFE, with no speaker-layout loudness
weights. This finite reconstruction is an estimator, **not** a certified
analogue peak or arbitrary standard loudness/compliance meter. Optional
explicit per-layout ceilings (-120..+24 dBTP) and required digital
silence/signal speaker names fail closed if unmet. No gain, normalization,
editing or downmix is applied; passing a ceiling does not certify
loudness, Atmos, playback quality or source provenance. Original project
and source media can be offline: the reviewed manifest binds the
delivered output bytes, QC does not re-render or replay source claims.

All package members use guarded bounded regular-file reads, refused
symlink/reparse inputs, streaming native samples and complete final
rehashes including the manifest after all layouts have been measured.
There is no stat-only cache. No package files or session state are
modified. The profile keeps the bed printer's same 120-second cue and
aggregate active sample bounds.

Independent native acceptance:
`KIMO_BIN=/path/to/kimo-mcp python3 tests/native_sound_bed_qc_stdio.py`.
This actually prints integer and float speaker beds, independently decodes
every word with FFmpeg, compares source and route math, direct 4x finite
convolution (including LFE and end-of-file support), stable DC/RMS and
correlation moments, and exercises reviewed, same-stat and malformed
refusals. On Linux, `KIMO_VERIFY_BED_LATE_RACE=1` additionally mutates an
actual first speaker file after its measurement handle has closed and
requires the final scored member rehash to refuse it.

### Assemble reviewed cue prints into a continuous BWF reel

Use `assemble_verified_native_sound_bed_reel` when the cue edits and
speaker routing have already been printed and reviewed. It takes 2–64
existing three-layout cue packages from `export_native_sound_bed_package`,
in explicit record order. It writes three masters and a provenance/QC
manifest to a **new** directory. It does not require the original
microphones, project, or clips to be online.

```json
{
  "dest_dir": "C:/prints/reel-01",
  "cues": [
    {"directory": "C:/prints/cue-A", "expected_manifest_sha256": "<reviewed A manifest SHA-256>"},
    {"directory": "C:/prints/cue-B", "expected_manifest_sha256": "<reviewed B manifest SHA-256>"}
  ],
  "container": "auto",
  "max_output_mib": 1024,
  "requirements": [{"layout": "surround71", "max_true_peak_dbtp": -1}]
}
```

Supply complete lowercase 64-digit SHA-256 values. All cues must be
native 48 kHz stereo, 5.1(side), and 7.1 beds in the **same** encoding,
PCM24 or FLOAT32, with matching BWF clock origin. The next cue must start
at the previous cue's exclusive end on both record and BWF sample clocks;
there is no implicit sorting, gap fill, overlap trimming or midnight
rollover. Compatible v1 and v2 cue manifests can be mixed. This is not a
general third-party WAV importer. Plain RIFF is used if the largest
member fits; otherwise auto selects RF64 for all three. Explicit
`riff` refuses a too-large reel; `rf64` also works on small reels. RF64
writes a real `ds64` with 64-bit RIFF, payload and sample-frame counts;
FLOAT32 also writes the whole-reel `fact` count. The output byte budget
(16–32768 MiB, default 1024) covers all three layouts together, including
headers and the sidecar. Preflight reserves 1 MiB for metadata. The
active session sample limit also applies across all 16 output channels.

The operation checks actual cue headers, full files, payloads, and
reported sample metrics while copying the native words unchanged. It
reopens each private master, checks that its PCM bytes are exactly the
ordered concatenation, and measures the whole stream. For example, two
individually passing cues can produce a reconstructed peak over the
ceiling where their last and first samples meet. The 4× meter does not
reset at that boundary; it includes the LFE and flushes only at the true
reel end. It never normalizes the master to make a failing ceiling pass.
Source and staged files are rehashed before create-only publication.
Failures leave the destination unpublished (or an existing directory
untouched); the project is not changed.

`manifest.json` (`kimo.native-production-bed-reel.1`) records reviewed
cue digests, source/reel offsets, BWF clock, output header and PCM hashes,
and per-speaker/pair QC. Use the returned complete manifest SHA-256 to
identify that print. These checks concern sample identity and the stated
finite peak estimator; they do not certify loudness, delivery compliance,
the upstream mix, or the acoustic quality of a movie soundtrack.

**Reproduce.** Requires the native MCP binary plus FFmpeg and FFprobe:

```sh
KIMO_BIN=/path/to/kimo-mcp python3 tests/native_sound_bed_reel_stdio.py
# Linux only: also force a live source mutation after its copy handle closes.
KIMO_VERIFY_REEL_LATE_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/native_sound_bed_reel_stdio.py
# Retain the actual technical cue/reel WAVs, manifests, result JSON and PNG.
KIMO_VERIFY_REEL_LATE_RACE=1 python3 tools/validation/native_sound_bed_reel_panel.py /path/to/kimo-mcp /new/evidence-dir
```

The test uses original technical impulses and deterministic mixed-rate
input, not music. It compares PCM words with an independent 48/96 kHz
route oracle and FFmpeg, parses actual RIFF/RF64 headers, and compares
continuous 4× peaks and named correlations with an independent reference.
Small forced RF64 files exercise decoding; the Rust test
`large_rf64_header_retains_u64_sizes_and_native_fact` separately checks
header arithmetic beyond 4 GiB without claiming a multi-gigabyte render.

### Print localization versions with one reviewed, language-neutral M&E

`assemble_verified_native_sound_localization` accepts the actual native
**FLOAT32** three-layout reels from the preceding assembler. It expects
the components already to have been authored and printed as separate,
complete Music, Effects and original Dialogue reels. Optional inputs are
a replacement Dialogue reel and a separately reviewed original
printmaster reference.

```json
{
  "dest_dir": "C:/prints/localization-01",
  "music": {"directory": "C:/prints/music", "expected_manifest_sha256": "<reviewed digest>"},
  "effects": {"directory": "C:/prints/effects", "expected_manifest_sha256": "<reviewed digest>"},
  "dialogue": {"directory": "C:/prints/original-dialogue", "expected_manifest_sha256": "<reviewed digest>"},
  "dub_dialogue": {"directory": "C:/prints/french-dialogue", "expected_manifest_sha256": "<reviewed digest>"},
  "original_reference": {"directory": "C:/prints/reviewed-original", "expected_manifest_sha256": "<reviewed digest>"},
  "container": "auto",
  "max_output_mib": 1024,
  "original_requirements": [{"layout": "surround71", "max_true_peak_dbtp": -1}],
  "dub_requirements": [{"layout": "surround71", "max_true_peak_dbtp": -1}]
}
```

Use complete lowercase SHA-256 pins and distinct native reel directories.
RIFF and RF64 input packages may be mixed. Every role must agree on the
complete 48 kHz record range and BWF origin/time reference; layout masks,
native speaker order, represented sample counts and actual headers are
validated, not guessed. A caller may label a silent but complete reviewed
role intentionally; no omitted intervals or arbitrary bus-tap mixtures
are auto-filled.

This operation writes `me/`, `original/` and, when supplied, `dub/`,
each with canonical `stereo.wav`, `surround51.wav` and `surround71.wav`.
The exact staged sample arithmetic for each word is:

1. M&E = round-to-binary32(binary64(Music) + binary64(Effects)).
2. Original = round-to-binary32(binary64(**actual stored M&E**) +
   binary64(original Dialogue)).
3. Dub = the same actual stored M&E plus the replacement Dialogue, with
   the same binary32 rounding.

Each rounding is IEEE nearest, ties-to-even. The two-stage grouping is
deliberate; it need not be bit-identical to an arbitrary three-input
float sum, differently grouped rounding, arbitrary overlapping bus taps,
or a mix with nonlinear master processing. All finite over-unity values
are preserved; a sum that overflows FLOAT32 is refused. No normalization,
limiting, integer requantization, pan, automatic dialogue separation,
gain, timing reconciliation or hidden processing is performed.
When a reviewed reference is supplied, actual original output words must
match the actual reference bit-for-bit on all three layouts, or nothing
is published. Without a reference the result correctly records
`original_reference_matched:false`.

The shared M&E is read back from the private stage and reverified while
each printmaster is created. Each version is reopened and its actual
native sample digest, continuous 4× true-peak estimate, speaker
measurements and correlation pairs checked. The optional
`me_requirements`, `original_requirements`, and `dub_requirements`
use the same explicit layout/peak/signal/silence checks as native cue
QC. Source reel QC claims are not trusted as an input-audio identity
oracle: the actual input header and all PCM/file hashes are checked
afresh. The source and output files plus manifests are collectively
rehashed before atomic create-only publication. The manifest records
the source role bindings, per-version identities and the actual M&E
payload digest used by each language. The active sample budget covers
all output layouts/versions; max_output_mib (16–32768) covers the
entire publication with headers and metadata.

The result does not certify arbitrary M&E source assignment, language
neutrality, dialogue intelligibility, translation quality, Dolby
Atmos, source provenance, loudness, or broadcast/film delivery spec.
It also does not pretend to recover a film score or dialogue from a
pre-existing mixed soundtrack. Original project media may be offline.

Native acceptance and retained proof:

```sh
KIMO_BIN=/path/to/kimo-mcp python3 tests/native_sound_localization_stdio.py
# Linux: also exercise rejection of a real source mutation after copy.
KIMO_VERIFY_LOCALIZATION_LATE_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/native_sound_localization_stdio.py
KIMO_VERIFY_LOCALIZATION_LATE_RACE=1 python3 tools/validation/native_sound_localization_panel.py /path/to/kimo-mcp /new/evidence-dir
```

The original nonmusical signal fixture uses native mixed 48/96 kHz
source edits, real W32 cue and reel packages, distinct complete speaker
routes, cancellation and over-unity floats, and a separately authored
original reference. An independent original-word and staged binary32
oracle compares every delivered sample with FFmpeg's actual decode.
Negative cases exercise reviewed-but-incompatible clocks, identities,
language reference mismatch, actual wrong headers/nonfinite words,
speaker/peak gates, no-clobber and a real same-stat late source change.

### Open-standard point-object sound exchange (BW64 + ADM)

`export_verified_native_adm_objects` exports explicitly selected native
production-sound mono lanes as **independent object essence and position
metadata**, not as a baked channel-based surround render. It writes a
new directory containing `programme.wav` (actual BW64), and a reviewed
`manifest.json` with source edit/clock identities.

```json
{
  "dest_dir": "C:/prints/object-scene",
  "programme_name": "Scene 42 sound objects",
  "record_start_sample": 24000,
  "record_zero_bwf_time_reference": "172800000",
  "sample_frames": 96000,
  "objects": [
    {
      "track_id": "<selected native mono production track>",
      "name": "Moving sound source",
      "blocks": [
        {"start_sample": 0, "sample_frames": 48000,
         "azimuth_deg": 30, "elevation_deg": 0, "distance": 1},
        {"start_sample": 48000, "sample_frames": 48000,
         "azimuth_deg": -30, "elevation_deg": 30, "distance": 1}
      ]
    }
  ]
}
```

The object list defines the actual one-based physical PCM track order.
Object names and track IDs must be distinct. Each selected track uses
straight, certified native PCM24 mono source edits at 48 or 96 kHz,
neutral clip/track state and real source FIR handles where required.
Native 48 kHz samples are retained, 96 kHz sources use the existing
centered exact-phase native FIR and nearest PCM24 quantization (ties
away from zero); overload refuses instead of clipping. Explicit gaps
in selected lanes remain digital zero. No stereo downmix, speaker gain,
normalization, clip automation, dialogue extraction or inferred object
position is applied in this deliberately strict route.

The ADM v1 point-object metadata uses **left-positive** polar azimuth
(−180..180°), upward-positive elevation (−90..90°), and normalized
distance (0..1, excluding zero). This convention is intentionally
different from Kimo's separate horizontal 5.1 speaker panner. Block
times are relative to the start of the exported programme. Every block
has a positive whole millisecond (48 samples), begins where the
previous block ends, and collectively fills the exact sample count.
The XML clock is therefore exact, not a rounded recurring decimal
sample fraction. Values are held with explicit zero-duration
position interpolation; this profile does not approximate arbitrary
smooth trajectories or infer the user's source positions.

The real BW64 wrapper provides 64-bit `ds64` RIFF/data/frame sizes,
WAVEFORMATEXTENSIBLE PCM24 at 48 kHz with **zero speaker mask** (the
tracks are not speaker channels), standard binary CHNA track-to-UID/
track-format/pack-format bindings, and UTF-8 AXML with programme,
content, audioObject, audioPackFormat, audioChannelFormat, exact
audioBlockFormat timing/position, PCM stream/track formats and UIDs.
The record and BWF-origin sample integers are preserved in the
reviewed sidecar; the AXML programme itself starts at zero. There is
no invented legacy BWF chunk or wall-clock timestamp.

Scope: 1–16 objects, up to 120 seconds and 4,096 position blocks per
object (16,384 total), within the active aggregate sample/FIR/source
and bounded 256 MiB output profile. The BW64 64-bit header is genuine;
the unit arithmetic test separately checks a larger-than-4-GiB size
without claiming a large-file output test. The actual reopened XML
graph and CHNA cross-references, exact file/PCM/header/metadata hashes,
stored sample peaks and live source SHA-256 checks precede atomic
create-only publication. Existing output directories are not replaced.

This is a narrow open-standard object-exchange profile, **not Dolby
Atmos**, a certified delivery profile, automatic speaker rendering,
binaural/HOA, ADM import, loudness certification or a claim of support
for every ADM renderer configuration.

Primary standards/guidance:
- [ITU-R BS.2088 (BW64)](https://www.itu.int/rec/R-REC-BS.2088/en)
- [ITU-R BS.2076 (ADM)](https://www.itu.int/rec/R-REC-BS.2076/en)
- [EBU's ADM coordinate system](https://adm.ebu.io/guidelines/reference/excursions/coordinate_system.html)
- [EBU ADM Renderer, open reference implementation](https://github.com/ebu/ebu_adm_renderer)

Native acceptance (no additional runtime dependency in the engine):

```sh
KIMO_BIN=/path/to/kimo-mcp python3 tests/native_adm_objects_stdio.py
KIMO_VERIFY_ADM_LATE_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/native_adm_objects_stdio.py
# In an isolated proof Python environment with official ear==2.1.0 and its dependencies:
KIMO_VERIFY_EAR=1 KIMO_VERIFY_ADM_LATE_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/native_adm_objects_stdio.py
KIMO_VERIFY_EAR=1 KIMO_VERIFY_ADM_LATE_RACE=1 python3 tools/validation/native_adm_objects_panel.py /path/to/kimo-mcp /new/evidence-dir
```

The fixture uses original technical impulses and mixed 48/96 kHz
pinned edits, with a real record gap and held boundaries. It checks
all actual essence bytes and metadata/clock/UID references independently.
When enabled, the unmodified official EBU EAR renderer validates the
actual exported BW64 and renders it to both BS.2051 0+5+0 and 4+5+0.
The oracle checks signed speaker anchors, exact held transitions at the
sample boundary, height channels and zero unintended LFE. Native
structural tests alone do not claim this external renderer verification.

### Import a reviewed foreign ADM point-object BW64 for native sound editorial

`import_verified_native_adm_objects` is the inverse interchange route
for the deliberately narrow point-object profile. It does not need a
Kimo source manifest or Kimo-generated identifiers. Give it an existing
foreign BW64, its **reviewed complete lowercase SHA-256**, a new absolute
output directory, and an explicit record placement/BWF record-zero
sample anchor.

```json
{
  "path": "C:/turnover/foreign-object-programme.wav",
  "expected_sha256": "<reviewed digest>",
  "dest_dir": "C:/turnover/editable-objects",
  "record_start_sample": 24000,
  "record_zero_bwf_time_reference": "172800000"
}
```

The actual BW64 ds64, native 48 kHz PCM24 sample representation,
physical track count, binary CHNA, and UTF-8 EBU/ADM v1 XML graph are
read from the guarded byte-exact source snapshot. ADM IDs can be
independently authored nonsequential uppercase hexadecimal values, and
CHNA rows, XML declarations, object/content references and metadata
chunks need not occur in physical track order. Each CHNA physical
column is resolved through the real unique UID, track/stream format,
channel, pack and object references; no mapping is inferred from ID
numbers, display names or XML order. Simple PCM and extensible
zero-speaker-mask PCM24 are admitted. AXML may follow data, and bounded
JUNK/PAD chunks remain in the byte-exact original. A narrow one-programme,
one-content, 1–16 complete single-channel object profile requires
one unique whole-programme object per physical track, explicit
contiguous whole-millisecond held polar position blocks, zero
interpolation and exact matching native sample counts. An omitted
distance uses the ADM normalized default 1. No unknown metadata,
unsupported gain/interaction/HOA/matrix/direct-speaker/nested/shared
formats, orphan/duplicate references, or rounded automation timing is
silently discarded. Nonadmitted files refuse, rather than degrading
the sound scene.

The package contains:

- `original.bw64.wav` — the complete byte-exact reviewed original,
  including its actual AXML/CHNA and ancillary chunks.
- `object-01.wav`, etc. — one independently verified RIFF mono BWF
  per physical source column, the original PCM24 words without a
  quantization/downmix pass. Each derives its exact first-sample
  BWF reference from the caller's explicit record clock.
- `sound.kimo` — a portable project with native playback clocks,
  relative media source paths, full pins and editable ordinary mono
  tracks. The imported tracks are initially **muted**: legacy stereo
  playback is not a correct object monitor. The importer does not
  mutate the current project. No persisted project schema change.
- `object-map.json` — actual source programme/content/object/pack/
  stream/channel/track/UID bindings, physical column identity, extracted
  PCM/file hashes, native track/clip IDs and explicit editable position
  blocks. The embedded `reexport_request_without_dest_dir` gives the
  native object export arguments in physical order.

Open the relocated `sound.kimo`, unmute the selected tracks
intentionally, and supply the re-export request plus a new `dest_dir`
to `export_verified_native_adm_objects`. The object map may be edited
explicitly (for example, changing the azimuth of a held block); it is
not a live position automation lane and does not automatically follow
arbitrary timeline retiming. Review new block/sample alignment when
editing their common time extent. An unchanged native clip split or
reordering of project tracks need not change object word/position
identity. Regenerated ADM IDs are allowed to differ from the original
IDs; the original remains byte-exact and the object map preserves the
lineage. The source's relative ADM timeline is not interpreted as
absolute BWF timecode or recording date.

The actual reopened project, native mono samples/headers/pins and all
source/package identities are checked before atomic create-only
publication. The foreign profile retains the writer's 120-second,
16-object and position block limits, with a bounded 512 MiB portable
package including the immutable original and mono files. This is
narrow open-standard point-object interchange, **not** generalized ADM
import, automatic position retiming, a speaker renderer, Atmos,
loudness certification, or a claim of all foreign programme/profile
support.

Reproduction uses real independent foreign metadata generated by the
official EBU ADM Renderer 2.1.0 model/AXML/CHNA API, retained in
`tests/data/foreign_adm_point_fixture.json`. Its nonmusical impulse
fixture wraps those descriptors independently, with intentionally
nonsequential IDs, permuted CHNA physical columns, and AXML after
audio. In a standard engine gate the committed independent fixture
needs no new package dependency. The optional official renderer proof
regenerates the same source descriptors using the actual SDK, renders
the foreign and native round-trip BW64 using unmodified strict
EAR 2.1.0, compares all speaker words, and verifies an explicit
height-position edit changes only the intended rendered sample
locations without altering source PCM.

```sh
KIMO_BIN=/path/to/kimo-mcp python3 tests/foreign_adm_objects_stdio.py
# With the official ear==2.1.0 proof dependency:
KIMO_VERIFY_EAR=1 KIMO_VERIFY_ADM_IMPORT_LATE_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/foreign_adm_objects_stdio.py
KIMO_VERIFY_EAR=1 KIMO_VERIFY_ADM_IMPORT_LATE_RACE=1 python3 tools/validation/foreign_adm_roundtrip_panel.py /path/to/kimo-mcp /new/evidence-dir
```

### Verified cinema sound Track File (SMPTE AS-DCP MXF)

`export_verified_cinema_sound_track` wraps the actual selected 5.1(side)
member of a reviewed **PCM24** native 48 kHz cue-reel package from
`assemble_verified_native_sound_bed_reel`. It produces a real plaintext
SMPTE OP-Atom MXF sound Track File at exact **24 frames per second**.
The optional local, verified CineCert AS-DCP SDK bridge is required;
see [the build/trust guide](../tools/asdcp/README.md). Missing or mismatched
bridge configuration refuses, and the application does not automatically
download or launch any caller-named external executable.

```json
{
  "directory": "C:/prints/approved-cinema-reel",
  "expected_manifest_sha256": "<full reviewed lowercase SHA-256>",
  "dest_dir": "C:/prints/cinema-sound-mxf",
  "max_work_mib": 1024
}
```

The selected source is the actual canonical `surround51.wav`, with
declared FL FR FC LFE SL SR order and the exact 5.1(side)
WAVEFORMATEXTENSIBLE mask. The native reel manifest can reference either
RIFF or RF64; the actual selected header, full file and physical sample
payload are independently reverified. Other layout descriptors must be
canonical but their audio is not read by this specific sound-track tool;
the manifest explicitly records that scope. The original source project
and media may be offline. The native record start and entire sample
extent must be aligned to the 24fps grid: 2,000 sample frames or 36,000
interleaved PCM bytes per edit unit. No last partial frame is padded or
trimmed, no channel is inferred/remapped/resampled and no normalization,
gain or clipping is applied.

The package contains `sound.mxf` and `manifest.json`. The AS-DCP
bridge authoring profile uses SMPTE labels and actual WaveAudioDescriptor
5.1 Configuration 1 ChannelAssignment UL
`060e2b340401010b0402021003010100`, matching the six physical cinema
channels. The SDK serializes and reopens the actual file, validates
descriptor/asset identity and index-locates/reads every edit unit, and
compares each native PCM word against the private exact source. Then
Kimo's independent native KLV parser checks the actual Primer property
bindings, SMPTE OP-Atom partitions, audio WaveAudioDescriptor fields
and assignment, source-package UMID/asset UUID, constant-byte index
and footer/RIP positions, exact edit-unit length/count and all physical
PCM payload bytes in order. Source, output and verified bridge binary
are fully rehashed around publication. A fresh MXF asset UUID is created
for each successful new export. The absolute BWF and record sample
clock lineage is retained in the reviewed sidecar, rather than claiming
an inferred recording timecode in the MXF. Temporary raw PCM and
private bridge copies are not published.

The native profile is bounded to 1–60,000 edit units within the
effective sample/day and work-space budget; max_work_mib (32–8192,
default 1024) covers the temporary exact source PCM, MXF wrap, metadata
and trusted bridge overhead. The destination must be a new absolute
directory; competing/existing publications and changed sources
fail closed. This is one **unencrypted sound Track File**, not a full
DCP, CPL/PKL/AssetMap authoring, picture or subtitle track, encryption/KDM,
Dolby Atmos, Dolby licensing, loudness pass, or DCI certification.
The relevant official reference is
[Digital Cinema System Specification, sound Track Files](https://dcss.dcimovies.com/latest/dcss.html);
the wrapping SDK is [CineCert AS-DCP Lib](https://github.com/cinecert/asdcplib).

Native acceptance requires the locally built trusted bridge to verify
the actual SDK-backed workflow. Without one, the ordinary native gate
tests safe missing-bridge refusal; a core unit gate also verifies
a genuine independently authored official asdcp-wrap MXF fixture,
including short/long edit units, altered actual metadata and PCM,
index/header contradictions and truncation. The optional full proof
checks both actual SDK-native RIFF/RF64 source wraps, independent
FFmpeg entire-payload decoding and a live late source and destination
competition race (Linux only):

```sh
KIMO_BIN=/path/to/kimo-mcp python3 tests/native_cinema_sound_track_stdio.py
# First set KIMO_ASDCP_BRIDGE and KIMO_ASDCP_BRIDGE_SHA256 as documented.
KIMO_VERIFY_CINEMA_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/native_cinema_sound_track_stdio.py
KIMO_VERIFY_CINEMA_RACE=1 python3 tools/validation/native_cinema_sound_track_panel.py /path/to/kimo-mcp /new/evidence-dir
```

All proof audio is original deterministic nonmusical technical signals.
A checked sample/data digest can reproduce exactly between exports,
but the full MXF file hash will differ when the SDK assigns fresh asset
and metadata instance UUIDs.

### Master all localized versions with one shared gain per speaker layout

`master_verified_native_localization` takes a caller-reviewed existing
native FLOAT32 localization package produced by
`assemble_verified_native_sound_localization`. It prints actual
PCM24 stereo, 5.1(side), and 7.1 BWF masters (a language-neutral M&E,
the original complete programme, and the optional dub). Instead of
normalizing each version separately, it selects **one common gain per
explicitly authored layout**, applied identically to every physical
speaker word in all versions for that layout.

```json
{
  "directory": "C:/prints/localization-float",
  "expected_manifest_sha256": "<reviewed complete lowercase SHA-256>",
  "dest_dir": "C:/prints/localization-pcm24",
  "container": "auto",
  "min_gain_db": -48,
  "max_gain_db": 12,
  "max_output_mib": 1024,
  "deliveries": [
    {"layout": "stereo", "target_lufs": -23, "tolerance_lu": 0.2, "max_true_peak_dbtp": -1},
    {"layout": "surround51", "target_lufs": -23, "tolerance_lu": 0.2, "max_true_peak_dbtp": -1},
    {"layout": "surround71", "target_lufs": -23, "tolerance_lu": 0.2, "max_true_peak_dbtp": -1}
  ]
}
```

The exact stored W33 version roles, their common BWF clock and shared
M&E digest bindings must be consistent. All actual source member
headers and PCM/file digests are reread; this is not a replay of the
original source project or an automatic dialogue-separation claim.

The native meter uses the **explicit ITU-R BS.1770-5** Annex 1 and
Annex 3 channel-weighting profile at 48 kHz, with the published
two-stage K-weighting coefficients, complete 400 ms energy blocks on
100 ms steps, absolute −70 LUFS gate and relative −10 LU gate. The
speaker weights are determined by the admitted nominal positions,
not inferred from arbitrary files:

- Stereo FL, FR: 1, 1.
- 5.1(side) FL, FR, FC, LFE, SL, SR: 1, 1, 1, 0, 1.41, 1.41.
- 7.1 FL, FR, FC, LFE, BL, BR, SL, SR: 1, 1, 1, 0, 1, 1, 1.41, 1.41,
  where rear BL/BR are nominal ±135° and side SL/SR nominal ±90°.
  The rear channels are **not** weighted like the sides. Heights and
  arbitrary channel/object layouts are outside this tool.

LFE remains included in sample and continuous example Annex 2 4×
true-peak reconstruction, including the true end of the programme.
Its loudness weight is zero. The original and dub each have an actual
integrated programme target and tolerance. M&E is a component, not a
complete programme; it is measured, but only its true-peak/PCM headroom
is constrained, not forcibly normalized to the same LUFS value.

A single gain can change the membership of the absolute loudness gate,
even when the relative balance is unchanged. The engine enumerates
the complete, strictly admitted unquantized gain intervals for each
programme's gate membership, intersects both language versions'
target tolerances and an all-version/sample/true-peak headroom cap
(including M&E and LFE), and deterministically chooses the midpoint
of the widest feasible common interval. It does not just subtract a
reported integrated loudness or choose an independent per-version
gain. There is a conservative half-LSB times FIR absolute-sum margin
in the peak bound for PCM24 quantization. If there is no shared
feasible gain within the admitted bounds, the operation refuses.
The actual reopened quantized output is the final authority; an
unquantized feasible interval does not guarantee that a particular
integer quantization passes the strict user tolerance.

Each source FLOAT32 word is multiplied by the chosen common linear
gain and quantized to signed PCM24, nearest ties away from zero,
with no dither, clipping, limiter or independent programme correction.
One mastered M&E is published for the layout; both language outputs
identify that common scaled bed and the actual identical gain.
Separately quantizing finished programme outputs need not exactly
equal adding separately quantized component stems. The tool **does
not claim integer stem-additivity** or re-run the original mix.

All actual PCM24 outputs are reopened, and new physical sample
digests, integrated loudness and continuous all-speaker true peaks are
measured on those real words; unmet requested targets or any changed
source/staged identity prevent publication. No existing path is
overwritten. The manifest records per-layout gain, target and common
feasible interval counts, actual input/output measurements, source
and output hashes, and mastered M&E identities. It preserves the
reviewed exact sample and BWF clock; RIFF or actual RF64 is chosen.
The profile admits 3–1800 seconds per programme (within active
aggregate sample and explicit total output-byte budgets), finite
gain bounds −96..+24 dB, three named layout targets −40..−8 LUFS,
tolerances 0.05..3 LU and true-peak ceilings −24..0 dBTP.
Explicitly reduce the allowed maximum gain if amplification is not
desired. No-signal, unattainable targets, or unsafe peaks fail closed.

This uses a specifically identified finite BS.1770-5 measurement
profile, not a certification of a later standard, acoustic hardware,
EBU broadcast delivery, Atmos, or subjective sound quality.
Primary references:
- [ITU-R BS.1770-5 Annex 1, 2 and 3 (including table 4/5)](https://www.itu.int/dms_pubrec/itu-r/rec/bs/R-REC-BS.1770-5-202311-I!!PDF-E.pdf)
- [EBU R 128 production recommendation](https://tech.ebu.ch/publications/r128/)
- [libebur128 independent open implementation](https://github.com/jiixyj/libebur128)

Actual acceptance:

```sh
KIMO_BIN=/path/to/kimo-mcp python3 tests/native_shared_mastering_stdio.py
# Optional independent SciPy direct filtering + libebur128 1.2.6
# (explicit nominal 7.1 channel labels), and Linux live races:
KIMO_VERIFY_LOUDNESS_REFERENCE=1 KIMO_VERIFY_SHARED_MASTER_RACE=1 KIMO_BIN=/path/to/kimo-mcp python3 tests/native_shared_mastering_stdio.py
KIMO_VERIFY_LOUDNESS_REFERENCE=1 KIMO_VERIFY_SHARED_MASTER_RACE=1 python3 tools/validation/native_shared_mastering_panel.py /path/to/kimo-mcp /new/evidence-dir
```

The genuine native four-second localization fixture uses original
technical sinusoidal segments and impulses (no copyrighted music),
weak windows crossing the absolute gate, and an M&E-only LFE transient
which cancels exactly in both complete programmes. The independent
reference re-evaluates all gain breakpoint regions, directly filters
and gates the actual words, compares libebur128 with explicit nominal
speaker labels, and independently reconstructs the finite 4× true
peak. FFmpeg extracts every final interleaved PCM word, which must
match the source and common-gain arithmetic. Refusal tests include
conflicting language levels, M&E-only headroom ceiling, no non-LFE
programme signal, invalid/stale source identity, a real late source
mutation and a competing output publisher. The reference package is
a validation dependency only; it is not silently used by the native
mastering engine.

# Linked PCM sound-post AAF

Call `export_aaf` with a local .aaf path and `audio_post:true` for a strict
sound editorial handoff, rather than a finished mix. Use `import_aaf` with the
same option to re-import independent editable audio clips. Overwrite is
explicit; failed imports are atomic.

- Actual original integer PCM RIFF/WAVE (including ordinary BWF) files stay
  linked, with measured native sample rate, channel count, bit depth and
  sample count. Sound source offsets use native sample units; record positions
  use 48 kHz edit units. Every sound edit is checked for exact representability
  on the relevant clocks; fractional samples are refused, not rounded.
- J/L sound edits follow Kimo's effective audio view. Overlapping sound is
  carried on independent lanes with matching channel counts, not guessed
  transitions. Muted clips/tracks and genuinely silent picture do not acquire
  fictitious sound references.
- Constant, uniformly linear or hold gain automation is preserved; static
  track gain is folded into clip gain. The actual AAF rational's 1/65536
  amplitude quantization error is reported.
- All lanes cover the picture runtime (ceil only at a fractional terminal
  picture sample) or a longer authored sound span. Import reports the exact
  sequence extent and terminal filler rather than manufacturing an audio clip.
  Extend the destination picture timeline if trailing inactive runtime matters.
- Kimo reads and verifies the generated AAF before publishing it: source
  locators/PCM descriptors, integer clip and filler positions, gain points,
  labels and tracks. A detailed edit map reports exclusive sample endpoints.
  Persistent A/V groups are validated before export; AAF carries their current
  projected sound samples, not the unrounded link ticks or picture-link identity.

## Boundaries

This is a linked-media edit handoff, not a DAW certification or fully mastered
mix. Current essence support is local mono/stereo 16-, 24- or 32-bit integer
PCM RIFF WAV, with a supported sample clock from 8–192 kHz. RF64, float WAV,
multichannel or broken-out references, embedded essence, compressed camera
sound, consolidated nonzero offsets, nested sound sequences, transitions,
fades, pan/ducking, nonlinear/mixed gain easing, clip effects, master/surround
processing and retimed media are refused rather than misrepresented. Consolidate
or bake unsupported sound to PCM WAV first. BWF time-reference tags stay in the
referenced original but are not converted to AAF source timecode. AAF marker
positions must be on the picture grid; the timecode slot's duration may round a
terminal subframe sample, while sound edit units are verified exactly. Original
media must remain available. The general-purpose legacy AAF/OMF path is
unchanged without `audio_post:true`.

## Self-contained embedded sound editorial handoff

For a small reel, ADR/dialogue scene or editorial selection that must open on
another workstation without the original WAV paths, use the same sound-only
plan and **explicitly** request actual embedded essence:

```json
{"path":"shot-sound.aaf","audio_post":true,"embedded_handles":2401}
```

Before exporting, `pin_original_media` on every used original WAV asset
and review its reported complete SHA-256. `embedded_handles` is the count
of additional **native sample frames on each side of every effective sound
edit**, not a duration in seconds, picture frames, or 48 kHz record units.
At 48 kHz, 2,401 samples is about 50 ms; at 96 kHz the same count is about
25 ms. Zero is an explicit choice to retain only used audio. If any
requested handle falls outside the original native recording, export fails
rather than quietly shortening it. The ordinary linked AAF behavior is
unchanged when this option is omitted.

The exporter merges overlapping or immediately neighboring selected source
intervals (per original, not by filename similarity). Separate intervals
become distinct AAF PCM sources. Each actual essence stream contains the
original interleaved integer sample words at native sample rate, channel
count and bit depth, unconverted. Each source clip's offset is rebased to
its own embedded interval; record placement, duration, lanes, fillers,
effective J/L edits and existing supported gain curves retain the linked
sound-post contract. The AAF contains actual `PCMDescriptor`, `SourceMob`,
`SourceClip` and `EssenceData` objects in compound storage, not WAV paths
or proprietary Kimo media pointers. The returned `embedded_sources` and
`edit_map` record source asset IDs, original full-file SHA-256, original
and embedded sample endpoints, available handles, and exact embedded PCM
SHA-256. The on-disk AAF's SHA-256 is also returned. These are export
provenance records, not additional arbitrary AAF metadata properties.

Every original is verified from the same full-hash RIFF stream that
provides the selected raw sample bytes; the original clock and sample
geometry are checked again on that stream. The staged AAF is reopened and
compared byte-for-byte, then parsed to verify actual embedded PCM, source
links, descriptor and all editorial geometry/gain before publication. All
source pins are verified again. The result is create-only, with existing
outputs and original/project content untouched on failure.

The bounded profile accepts complete RIFF PCM mono/stereo 16/24/32-bit WAV
on the linked sound-post sample lattices, canonical PCM/extensible PCM fmt
and a single fmt-before-data chunk. Common recorder metadata chunks (bext,
iXML, axml, cue, INFO/adtl LIST), padding and odd chunk sizes are accepted
but are **not** cloned to the AAF. Unclassified or playback-changing RIFF
chunks, RF64, float/compressed and unsupported source formats are refused.
Limits: at most 2,048 edits, 256 consolidated PCM sources, 4 GiB aggregate
original-file bytes, 16 MiB exact selected PCM and 32 MiB final AAF, subject
to session resource limits; 0–384,000 requested native handle samples per
side. There is no implicit resampling, gain application, fades, arbitrary
transition handling, source timecode translation, BWF/iXML transport or
DAW certification claim. Strict Kimo AAF import remains linked-only;
embedded extraction into a verified media package is a separate workflow.

The stream byte-order discriminator is distinct from the AAF property's
little-endian index/name encoding (see [AAF Stored Format, §1.2.1.10.3](https://aaf.sourceforge.net/docs/StoredFormat.pdf)).
For opaque already encoded EssenceData, Kimo writes the unspecified (`U`,
`0x55`) marker recognized by [pyaaf2](https://github.com/markreidvfx/pyaaf2),
with no byte-order conversion of the actual PCM. The vendored craft-aaf
reader still handles the previous `L` marker as opaque bytes; malformed
marker framing refuses. No part of the linked-only writer is changed by
this correction. The embedded profile refuses rounded broadcast labels
(e.g. 29.97), accepts the exact representable rational clock (30000/1001),
and reopens to verify the declared composition timecode and geometry.

`tests/embedded_audio_aaf_stdio.py` always uses a standard-library independent
compound-storage/AAF reader for actual descriptors, raw EssenceData and the
composition-to-master-to-file Mob graph. With optional external test-only
MIT-licensed `pyaaf2` 1.7.1 installed, `KIMO_VERIFY_PYAAF2=1` additionally
requires that independent library to resolve the same edit, gain and essence
data while every original WAV path is offline. No new runtime dependency.

## Verified embedded AAF return into an editable sound project

The separate `ingest_verified_embedded_sound_aaf` command handles a
reviewed, self-contained sound-only AAF without changing the current project:

```json
{"path":"/work/facility-return.aaf","expected_sha256":"<reviewed full SHA-256>","dest_dir":"/work/verified-sound-return","canvas_width":1920,"canvas_height":1080}
```

Its first production import profile is deliberately limited to **native
48,000 Hz mono/stereo integer PCM16/24/32**, one flat composition, exact
48,000/1 zero-origin sound lane slots with explicit track numbers, raw
embedded `EssenceData` and explicit `PCMDescriptor`, a complete zero-origin
file SourceMob and whole-file MasterMob reference, and positive, exact
sample Clip/Filler ranges. It independently validates the actual object
classes, dictionary definitions, MobIDs and both source-slot hops instead
of using default values from the general AAF interchange reader. The
optional standard clip gain is restricted to constant or linear/hold
amplitudes on the exact 1/65536 lattice in 0…4, with exact absolute
normalized control-point sample positions. No pan, transitions, nested
compositions, markers, arbitrary metadata, external locators, missing or
unreferenced essence, unequal track extents, ambiguous descriptor fields,
big-endian streams, or higher sample rates are silently flattened.
In particular, a 96 kHz source with an odd native handle can land between
48 kHz mixer samples. Import refuses this rate/phase rather than adding,
dropping or rounding a sample; its original embedded export remains useful
for external native-rate editing facilities.

A successful new package contains:

- `source.aaf`: the original reviewed AAF byte-for-byte.
- `media/source-NNNN.wav`: each complete raw embedded stream in a normal
  RIFF PCM header, all native integer words, channels and handles untouched.
  Source filenames are deterministic ordinal names, **never** derived as
  paths from arbitrary Mob names.
- `sound.kimo`: a normal editable project with separate sound lanes, exact
  48 kHz source/record positions, relative WAV paths and complete media
  pins. `canvas_width/height` is a blank working canvas, not claimed source
  picture data. If AAF terminal filler extends beyond the final sound clip,
  a clearly named muted, invisible audio-only extent carrier
  preserves runtime without synthesizing PCM or picture. Its identity and
  precise silence length are explicitly reported. The structural track is
  unlocked so switching or editing the project behaves normally.
- `sound-map.json`: actual Mob and slot identities, original AAF hash,
  native WAV and PCM hashes, exact source and record ranges, supported
  gain, original labels, and explicit composition timecode/rate/drop flag.
  The editable project's record samples stay relative to sequence zero;
  source timecode, recorder metadata and project picture are not invented.

The command checks the reviewed SHA and all source/clock/length contracts
before creating a private staging directory. Every actual staged member
is reopened and compared, extracted PCM sample bytes are verified, project
serialization is reopened, every relative pin/range/gain and terminal
extent is revalidated, and the input AAF full hash is checked again before
atomic Windows/Linux create-only publication. A failed input cannot
replace an existing package or change an open project. Move the complete
folder and load `sound.kimo` to work; no input AAF or original workstation
recording path is needed for playback. Limits: 32 MiB input AAF, 16 MiB
complete embedded PCM, 256 source files, 256 sound lanes, 2,048 edits and
bounded gain points, plus normal session resource limits.

**Standard gain identity correction:** per [AMWA AS-01 §§12.17–12.18](https://static.amwa.tv/as-01-aaf-edit-protocol-spec.pdf), gain and pan
are different operations. The `MonoAudioGain` standard identifier is
`9D2EA894-0968-11D3-8A38-0050040EF7D2`; the previous vendored writer used
`…893`, which is `MonoAudioPan`. This narrow correction follows upstream
craft-aaf's documented fix (craft-libs #4335). Newly written gain-bearing
AAF bytes intentionally change to the correct identifier. Historical old
files remain readable **only** if their actual dictionary explicitly
labels that identity `Mono Audio Gain`, declares one non-timewarp sound
input and exactly Amplitude, and the group has just that Amplitude
parameter. Standard Pan, including genuine `ParameterDef_Pan`, is not
converted to gain. This is interchange integrity, not DAW certification.

The gated `tests/verified_embedded_sound_aaf_stdio.py` uses the independently
pyaaf2-authored files in `tests/data/foreign_embedded_sound.aaf` and
`foreign_embedded_pan.aaf`; the source and edit oracle is in
`foreign_embedded_sound.json`, with reproduction helper
`tests/embedded_aaf_foreign_fixture.py`. The MIT-licensed pyaaf2 1.7.1
writer created standard PCMDescriptor/EssenceData and standard gain/Pan
objects from original deterministic nonmusical technical words. The
fixture is not a Kimo-export round trip, and no pyaaf2 dependency is needed
to run the native gate. Independent CFB inspection, native PCM source
byte and actual playback verification, relocation, edit/undo/reload and
re-export, malformed metadata, correct standard Pan refusal and old
labelled gain compatibility are checked separately.

The verified return additionally rejects an actual standard gain dictionary
that explicitly declares timewarp, non-sound data, anything other than one
input, other-than-Amplitude parameters or a non-Rational Amplitude type.
Optional omitted declarations do not override the actual typed Rational
values and exact edit geometry. Reviewed input reads require a bounded
regular file handle, not just a pathname check: Unix opens do not follow
symlinks or wait on special pipes; Windows opens the reparse object itself
and rejects reparse attributes on the returned handle. The input is
rechecked before publication. No change to the PCM source payload or
standard gain export identity is introduced by these admission checks.

For the verified embedded transfer only, a StrongSet index must have an exact
record count/length, a supported 16- or 32-byte identity width, one reference
per entry, distinct local keys and distinct serialized search keys. Every
search-key byte is compared with the referenced object's actual identity.
Content and dictionary collections must be identity-indexed sets using the
correct MobID/DefinitionObject key, not vectors. The independent pyaaf2
OperationGroup.Parameters set uses an Identification (1B01) index tag for
the actual Parameter.Definition (4C01) identity; only that specific
convention is accommodated, still requiring every key byte to agree.
Conflicting Mob, essence, dictionary, parameter and metadata index keys
are rejected, even when the child storage objects themselves appear valid.
The previous permissive linked/interchange parser is not changed. The
native gate additionally mutates the foreign fixture's actual CFB index
streams, with a fresh SHA for each invalid input, to exercise refusal and
transaction invariance.

## Certified mixed-native sample-phase editing (48 and 96 kHz)

Pin an audio-only source with `pin_original_media` and enable
`set_native_pcm_clock {"clip_id":"…","enabled":true}`. This opt-in
profile stores the verified original WAVE SHA-256, byte count, native PCM
format, source frame count and the named sample reconstruction profile in
the clip. It requires reader schema 24 (including histories and explicit
clock operations in project templates). It does not bake, trim or
transcode the original. Disable the certificate explicitly before
changing to an unsupported clock or processor.

The initial profile admits bounded size-consistent RIFF mono/stereo WAVE,
48/96 kHz PCM16/24/32 or FLOAT32 (including correctly declared supported
WAVEFORMATEXTENSIBLE), at most 64 MiB and 120 seconds per source. Every
decode reads the complete admitted original exactly once from the same
bounded regular handle and compares SHA-256 and actual header fields.
There is no timestamp guess, FFmpeg approximate seek, source-lattice
rounding or fractional 48k record coordinate. An edit's record start and
duration are whole 48k sample frames; the source in-point is a whole
frame on its actual native clock. A 96k edit may start on an odd native
sample. Its local record sample `i` is reconstructed at
`native_start+2*i`, not `round(native_start/2)+i`.

48k samples are decoded directly (mono maps to two equal-power stereo
channels). For 96k the named
`native_pcm_48_96_kaiser257_v1` profile uses a symmetric 257-tap
DC-normalized f64 Kaiser filter, beta 10.5, 22.5 kHz cutoff before exact
2:1 decimation. Both channels share the same centred kernel. No group
delay, no source clipping, and zero extension only at the real file
boundary, not the cut or requested playback window. This retains
native-source phase and antialiases frequencies above the 48k mixer
Nyquist. Ordinary unmarked clips keep their prior decoder behavior.
The output mixer remains 48k stereo, not a native 96k master.

The profile uses the shared strict and checked mixer paths, normal
top-level sample-lattice edits, source reads, continuous reference
mixing for ranged exports, and a revision-scoped continuous playback
mix for preview chunks with fresh source checks before new windows.
Exact PCM source playback is preserved across a normal split, trim,
save/reload and range selection. Output encoding/quantization remains
explicit: stereo WAV24/full mix and MOV PCM24 range, preview chunks
PCM16, draft video AAC. No claim that AAC is sample-byte-lossless. Prior
outputs are not replaced if source identity checks fail before native
audio delivery publication. Existing content-pin checks remain active.

First profile is intentionally bounded: only top-level forward
audio-only clips, no nested/linked A/V/surround routes, nonunit rate,
fractional record positions, clip temporal filters or timewarp,
transitions or split offsets. The existing stereo gain, fades,
keyframes, pan and master path remain separate from source
reconstruction. Unsupported routes fail rather than silently
substituting legacy source seeking. Legacy timeline interchange and
media-free template packages cannot preserve this certificate.

### Optional portable embedded 48/96 kHz return

`ingest_verified_embedded_sound_aaf` with **`native_phase:true`**
extends the prior 48k-only profile to strict mixed native 48/96 kHz raw
integer PCM. The default request remains 48k-only. SourceMob,
PCMDescriptor and MasterMob native edit clocks must agree exactly;
composition sound lanes always have 48k record edit units. A
SourceClip's StartTime is in the referenced native MasterMob units,
while its Length is in its containing 48k record slot. Its consumed
native extent is checked as record length times native rate/48000.
No source offset is rounded or sample inserted/deleted. The original
AAF and complete raw PCM WAVs, original identities and timecode
provenance, and schema-24 sample-phase clock certificates travel in
one new atomic portable package. The mixed output manifest version
2 records each edit's native source-rate, in and out sample frames
alongside its 48k record ranges.

The strict `export_aaf(audio_post:true, embedded_handles:N)` path
permits a certified native source's odd 96k source in-point when its
actual pinned integer PCM geometry agrees. To avoid changing
reconstruction at consolidated clip edges, a certified 96k source
requires **at least 128 native handle samples on each side** of every
edit. All requested handles must actually exist; otherwise the
export refuses. Kimo's independent re-open then checks the actual
embedded selected bytes and native references. With these handles,
a native-phase re-import can reproduce the exact same selected
48k stereo sample mix without the original source path. This
preserves raw native PCM and supported editorial geometry, not the
same proprietary resampling response in other DAWs. Legacy linked
and non-strict AAF routes refuse certified native clips.

`tests/native_pcm_clock_stdio.py` derives independent two-sided f64 FIR
coefficients, exact native source positions and float32 mix samples
from original nonmusical technical tones and impulses. It measures
passband/stopband, odd/even phases, impulse centre and FLOAT32
headroom, checks split/trim/save/reload, real whole WAV24 versus
cropped ProRes-alpha PCM24 audio, real draft PCM hash and live
preview PCM16 chunk, and typed refusals. `tests/native_pcm_clock_aaf_stdio.py`
uses the genuinely foreign mixed-rate AAF authored by independent
MIT-licensed pyaaf2 1.7.1 in `tests/data/foreign_native_phase_48_96.aaf`.
It checks actual standard descriptors/source clocks, unchanged
complete extracted native samples, portable reopening and odd
129-native-sample handle re-export/re-ingest with original paths
offline. The fixture regeneration helper is test-only; no new
runtime dependency and no listening-quality or DAW certification claim.

The certified native-linear clock accepts explicitly metadata-only WAV
chunks (BWF `bext`, `iXML`, `axml`, `cue `, `JUNK`, `PAD `, and
`LIST INFO/adtl`); contradictory fact counts, alternate sample timelines
such as playlists/loops/`wavl`, and unclassified chunk layouts refuse.
Strict embedded AAF export also checks the original entered pathname
before resolving it, opens actual bounded regular handles without
following symlinks or Windows reparse objects, and rechecks the names
and complete source hash before publication. On Unix a replaced
symlink or FIFO is refused; the latter does not wait for a producer.
The native gates exercise actual playlist/unknown RIFF chunks and
regular-handle source substitution as well as schema-24 historical and
template reader gates. Legacy linked AAF reader/writer policy remains
unchanged.

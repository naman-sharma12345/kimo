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

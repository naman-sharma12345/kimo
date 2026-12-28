# Explicit clip-local pitch-preserving tempo

Historically Kimo's ordinary playback mixer and strict PCM inspection
used different seek rules. A positive nonunity speed clip with a
nonzero source in-point could lose sound in strict inspection: decoding
the entire source prefix through a tempo filter and then skipping an
unscaled **output** sample count is not a source-time crop. Changing
every existing project implicitly would also change already authored
sound. This profile is an explicit, versioned choice; old projects have
no new field and continue to use their original playback/inspection
semantics.

## Supported first profile

- Top-level media/audio-only clip, constant forward speed 0.5 through
  2.0x. Unity speed is an exact sample crop with no tempo transform.
- Pinned native stereo 48 kHz integer PCM16/24/32 or finite float32
  WAVE (forced WAVE demuxer, local file-only protocol, single audio stream, sample timebase, zero source origin). A
  non-PCM/camera source must be conformed to an authorized native WAVE
  first. The normal float32 mixer is not an integer32 bit-preservation
  guarantee.
- Record start, source in, record duration and source duration
  (`duration * speed`) must all align to the 48 kHz sample lattice.
  Record start and source endpoint are bounded to 2 hours in this
  initial profile. Output clip extent is 4096 through 5,760,000
  samples (up to 120 seconds), with at most 240 seconds of source
  data. Normal lower session memory caps may further limit the window.
- No nested composition/reusable sequence, persistent A/V link, authored
  surround graph, clip inserts, audio pitch shift, reverse, J/L extension,
  speed ramp or time-remap. Volume, pan, ducking and volume fades are
  still applied by the shared mixer after the tempo transform.
- The crop uses a fixed source-zero sample ordinal, not a fresh timestamp
  seek. Source stream duration and actual selected float32 word count are
  independently checked before any stretch; missing source samples are
  errors, not permission to pad. Work to decode a deep source prefix
  is not constant-time. Exact crop uses bounded memory, at most a
  single window of temporary raw float32 PCM, and normal guard/deadline
  cancellation. Original file is never modified.

## MCP workflow

Import/pin a native waveform, place the audio clip with its desired
source in, project start and duration, and use `set_speed` **before**
enabling this profile:

```json
{"clip_id":"clip7","speed":0.5}
```

```json
{
  "clip_id": "clip7",
  "tempo_conform": {
    "profile": "clip_local_tempo_v1",
    "max_tail_pad_samples": 0
  }
}
```

`set_audio` accepts the optional object above. Authoring actually
measures the transformed sample count and returns
`tempo_conform_receipt`: absolute source start/end/length, selected
source float32 payload SHA-256, pinned original SHA-256, natural
tempo output length, target length, actual terminal padding/truncation.

FFmpeg's pitch-preserving constant-rate `atempo` can produce a natural
length a little different from the mathematically exact record length.
We trim only terminal excess (bounded to 4096 samples), and **default
to refusing** any shortage. If a particular creative edit explicitly
accepts a short silent tail, the caller can specify its approved maximum
(integer 1 through 2048 samples, about 42.7 ms at most).
The actual padded count is never inferred from the requested maximum.
Missing source or zero transformed output still refuses even with a
pad allowance. A new `inspect_audio_tempo` read-only tool returns the current
actual receipt without changing project state.

The resulting clip contributes exactly its authored record sample
extent. Strict inspection, live streaming preview, draft range preview, full mix and sparse range exports all invoke
the same clip-local source crop and time-stretch; a partial output
range does not reset tempo history at the range boundary. Live previews use absolute floor-with-ULP-snap sample endpoints (the same mapping used for picture-frame endpoints); their final chunk stops at actual programme duration, not an extra padded picture frame. Draft previews share the picture-frame-to-sample mapping of master export. Each such
range may have to reprocess the full admitted intersecting clip window, including its bounded decode prefix; no cross-range cache or arbitrary long-source real-time guarantee is asserted. Other globally stateful processors can still require the existing memory-bounded reference mix. Legacy projects without audible opted-in clips keep their previous preview route.

`atempo` preserves pitch by algorithm design (rather than varispeed
pitch shifting), but local transient/phoneme phase can move within a
stretch. This is not a claim of sample-exact interior A/V lip-sync or
formant-perfect time warping. The source crop/record endpoints and
tested rendered samples are exact within the admitted profile.

For `read_samples` on an opted-in clip, the `source` stage clears clip filters but retains its explicit tempo clock. Use file/native-channel inspection for the unretimed original source words.

A time-stretch operates on one fixed source window. Source trim/split,
speed/media changes and implicit copies of an active tempo window
are refused transactionally instead of restarting the transform and
silently changing retained audio. Aligned project moves, ordinary
envelopes and deletion remain available. Clear the profile explicitly
with `set_audio {"clip_id":"clip7","tempo_conform":null}` to edit again,
then re-enable and inspect the newly authorized source window. For
workflows requiring seamless splits, publish the processed PCM audio as a
1x stem first. Legacy timeline interchange of audible tempo-profile
clips refuses rather than silently discarding the clock/endpoint policy.

## Compatibility and verification

The optional `audio.tempo_conform` field is omitted from old clip JSON.
Projects using this profile, including applicable saved templates/history,
require reader schema 20. This is deliberately separate from independently
versioned color/profile features. A lower header cannot disguise the new
clock. Prior projects remain at their own required reader schema; no global
migration. Invalid profile authoring and unsupported structural edits leave
the project/history unchanged. A saved source remains subject to the
normal pinned-original verification. Every opted-in clip decode verifies the exact canonical local source path and its full pinned SHA/byte count immediately before and after processing, including preview/range and actual inspection routes. This adds source-file I/O and detects persistent identity drift; it does not claim race-free file/path resolution against an adversarial replace-and-restore. A source picture-only analysis or legacy path without project identity cannot reinterpret an active tempo profile.

The test fixture contains two distinct synthetic tones (300 Hz then
900 Hz) and an independent transient marker, not copyrighted music.
A separate direct FFmpeg reference selects the exact native PCM sample
window before tempo; native tests compare all output float samples, preview
hashes, contiguous/ranged mixing, pitch crossing count, undo/redo,
source immutability, schema/refusal and save/reopen. Exact natural output
length is measured for the installed FFmpeg; cross-version transient or
floating-point identity is not assumed.

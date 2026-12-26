# Persistent authored 5.1 print

`set_surround_mix {graph: ...}` authors a saved 48 kHz six-channel delivery
graph. `inspect_surround_mix` exposes its topology and processing order.
`export_surround_master {path: "master.wav"}` without routes uses that graph;
`export_audio_as` with channels=6 and WAV uses the exact same print when authored.
`set_surround_mix {graph: null}` removes it, restoring one-shot route delivery.
A graph is round-tripped in project files and changes are undoable.

The authored discrete print remains a separate delivery from the ordinary
legacy stereo timeline audio. When a project has an authored graph,
legacy audio-bearing movie/audio deliveries return an explicit
`audio_mix: "legacy_stereo"` and `audio_losses` entry marking the graph
omitted; an asynchronous fast job can instead disclose its direct FFmpeg
mix, source audio copy or no-audio path, based on its start snapshot.
This disclosure does not change their existing PCM or claim that an
ordinary movie contains the discrete master. Picture-only exports and
native surround master/stem exports are unaffected. Print the native
5.1 master or stems separately for a discrete studio handoff.

```json
{
  "routes": [
    {
      "track_id": "track1", "source": "stereo_mix",
      "map": ["FL", "FR"], "bus": "dialogue",
      "stage": {"gain": {"keys": [{"sample": 0, "db": -3}, {"sample": 48000, "db": 0}]}},
      "sends": [{"bus": "room", "gain": {"db": -9}}]
    },
    {"track_id": "track2", "source": "native_5_1", "bus": "dialogue"}
  ],
  "buses": [
    {"id": "dialogue", "stage": {"gain": {"db": -1}}},
    {"id": "room", "stage": {"inserts": [
      {"kind": "fir", "coeffs": [0.25, 0.5, 0.25], "speaker": "FR"}
    ]}}
  ],
  "master": {"channel_gain_db": [0, 0, 0, -4, 0, 0]},
  "limiter_ceiling_db": -1.5
}
```

- Speaker order **FL FR FC LFE SL SR**. Input is typed: stereo mix (explicit
  stereo conversion) or declared lossless native 5.1. The bus clock is 48 kHz;
  [high-quality source-rate conform](SURROUND_NATIVE_SRC.md) also accepts
  common native sound-post rates with precise source timestamps. Ingress maps
  channels by speaker or the existing surround panner. Thereafter every
  named bus is six independent channels. No hidden upmix. Explicit saved native routes can opt into
  [sample-clock tape-rate/reverse conform](SURROUND_TAPE.md); ordinary
  unity-forward and independent legacy stereo behavior are unchanged.
- Each route has a primary destination and up to eight post-fader sends to
  distinct destinations. Named submixes similarly target another submix or
  master. Up to 16 submixes and 128 unique track routes. DAG validation rejects
  feedback, missing/ambiguous track references, duplicate destinations,
  and invalid automation before mutation. Deleting a referenced track or
  grouping routed tracks requires an explicit graph change.
- A stage runs ordered FIR and [linked compressor/sidechain inserts](SURROUND_DYNAMICS.md) and
  [learned noise-print restoration](SURROUND_NOISE_RESTORE.md), then sample-domain fader automation and
  per-speaker gain. The stage's mute silences both primary and send outputs.
  Symmetric odd FIR (1–129 taps, all six or one named speaker) is evaluated
  centered, deliberately compensating its integer delay. No unsupported
  plugin formats or arbitrary-latency effects are implied. Gain in dB is
  interpolated linearly between absolute sample keys; keys hold outside
  their span. Clip audio and existing source strips run before this graph.
- Raw source tracks are no longer mastered independently for surround;
  intermediate peaks above unity can cancel or be attenuated before the
  master. This corrects the prior one-shot stereo route limiter. The authored
  master may enable a 5 ms, linked six-channel sample-peak limiter with 80 ms
  release. Its ceiling is sample-peak, not a certified true-peak meter. A final
  instantaneous **common** attenuation preserves channel balance at the
  ceiling. With limiter omitted, over-range output is an explicit error;
  `output_gain_db` trims before master safety. Peak reports are per channel. Optional measured loudness, independently verified true-peak ceiling and uniform-gain normalization of the printed PCM are described in [Surround delivery](SURROUND_DELIVERY.md).
- FIR, compressors, learned noise restoration and limiter renders compute continuous program state on disk; a frame
  crop is cut only after that state is established (including future
  lookahead). Static and envelope-only routes need only the requested range.
  Temporary 32-bit float buses, 24-bit WAVE/RF64, same-volume staged publish,
  cancellation and still-existing exact-native-PTS checks protect masters.
  Each simultaneously materialized bus costs 24 bytes/sample frame on disk;
  the ordinary stereo source mixer remains bounded by available memory.

This is an authored **offline surround print workflow**, not a general
real-time DAW, native 5.1 interactive preview, or immersive/Atmos print.
Explicit [native lossless surround movies](SURROUND_MOVIE.md) mux the authored
graph without substituting stereo. Legacy stereo movie/preview/export continue
using their stereo mix.
Selected same-clock float bus taps and optional master can also be delivered
in an atomic [surround stem package](SURROUND_STEMS.md). Standalone master
prints use six-channel PCM24 WAV/RF64; explicit movie profiles use the same
verified PCM in lossless containers. Unsupported legacy lossy six-channel
delivery rejects when authored, rather than substitute the old upmix. Native
master loudness delivery uses its own verified contract. Omitted legacy graph preserves old project serialization.

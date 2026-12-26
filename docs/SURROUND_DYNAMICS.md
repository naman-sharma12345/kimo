# Linked surround compressor and post-fader sidechain

The authored discrete 5.1 graph accepts ordered compressor inserts, either
using its own input as the detector or a named post-fader submix as an
external key. For speech ducking, route ambience/effects to a bed submix and
speech to a dialogue bus; put a compressor on bed with `key_bus:"dialogue"`.
The dialogue still reaches master normally. For invisible triggering, set
`detector_only:true` on the key submix. The graph must reference that bus,
and it cannot also have audible sends or an alternate destination.

Example submixes (ordinary track routes feed `bed` and `dialogue`):

```json
[
  {"id":"bed", "stage":{"inserts":[{
    "kind":"compressor", "key_bus":"dialogue",
    "threshold_db":-24, "ratio":4, "knee_db":6,
    "attack_ms":8, "release_ms":200, "lookahead_ms":10,
    "detector":"rms", "rms_ms":20, "detector_speakers":["FC"],
    "makeup_db":0
  }]}},
  {"id":"dialogue"}
]
```

Two separate signals really exist: the audio through the insert and the
detector signal. The latter is the post-insert, post-fader, post-mute
six-channel key bus, never mixed into the compressed signal. The graph
adds key-dependency edges to audio routing and send edges; processing order
includes these dependencies. A loop through either kind is rejected.
A route insert can self-compress; external keys are supported on submixes
and master, not route inserts (route input stages precede all submixes).
Put a route into a named submix to use an external key.

## Exact DSP contract

All six output speakers use one common scalar, preserving phase and
spatial channel balance. Signed PCM is never summed into a mono key.
Select the speakers contributing to the detector. Default FL/FR/FC/SL/SR
excludes LFE pumping; choosing LFE explicitly includes it. Peak detector
uses maximum absolute selected speaker; RMS uses the largest per-speaker
causal rectangular window mean-square (fixed-length zero padding at
programme start). The window uses positive prefix/suffix sums rather than
subtracting a departing huge power, so a very loud finite internal key cannot
erase the retained quiet powers by cancellation. A common gain reduces every speaker, including LFE,
regardless of detector selection. RMS isn't LUFS.

Threshold T in dBFS, ratio R, knee width W in dB. For input detector level
x in dBFS relative to T, requested positive reduction is zero below
−W/2, (1−1/R)(x+W/2)^2/(2W) inside the soft knee, and
(1−1/R)x above W/2. W=0 is a hard knee. Lookahead holds the maximum
requested reduction over [current sample, current+lookahead] inclusive,
truncated at the actual programme end. Smooth requested reduction in dB
with attack on increasing reduction and release on decreasing reduction:
a = 1−exp(−1/(48000*time_seconds)), new = old + a*(requested−old).
Time=0 is instantaneous. A time constant is the 63.2%-step time, not a
claim of any particular analogue model. Makeup dB follows the smoothed
reduction. Feed-forward/log-domain design and soft knee follow the
general principles in [Giannoulis, Massberg and Reiss, JAES 2012](https://aes.org/publications/elibrary-page/?id=16354);
the explicit lookahead window and linked speaker selection define this
engine's own deterministic implementation.

| Control | Range | Default |
| --- | --- | --- |
| threshold_db | −96…0 | −18 |
| ratio | 1…40 | 4 |
| knee_db | 0…24 | 6 |
| attack_ms | 0…2000 | 10 |
| release_ms | 0…10000 | 100 |
| lookahead_ms | 0…100 | 0 |
| makeup_db | −24…24 | 0 |
| detector | peak or rms | peak |
| rms_ms | 1…1000 | 10 |
| detector_speakers | 1–6 unique speaker names | FL FR FC SL SR |
| key_bus | named submix or null (self) | null |

Lookahead and RMS windows use nearest integer samples at 48 kHz.
Output is compensated offline: no shift in source/program clock, including
at submix and master. Crops replay full state and future key then trim;
not independent chunks with reset envelopes. Memory for key analysis is
bounded by the maximum RMS and lookahead windows, with the existing
session budget, and audio is streamed through disk-backed buses. Only
referenced processed key buses are retained until their consumers finish.
An invalid graph, allocation failure or processing/cancellation error
cannot replace a prior master. The compressor is not a ceiling guarantee;
the existing shared sample limiter and actual PCM true-peak delivery
verification remain available after it.

Saved projects with compressor or detector-only bus require reader schema
6; untouched older graph files keep schema 4. Tests compare real discrete
PCM24 against a direct sliding-window/static-curve/attack-release oracle,
check exact cropped state, sidechain filter selection, lookahead and
linked gain, schema roundtrip, feedback/missing key refusal and silent
detector-only routing.

Supported scope: authored offline 48 kHz six-channel WAV/RF64. No
third-party plugin ABI, multiband crossover, dynamics automation or
interactive low-latency monitor claim.

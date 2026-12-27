# Native recorded LTC dailies synchronization

The engine can now recover the forward SMPTE longitudinal timecode (LTC)
**actually recorded on a selected PCM audio channel**, rather than relying on
common audio content, a guessed source label, or a container's advertised
nominal frame rate. This is a complementary workflow to `sync_clips`, which
handles waveform correlation and explicit/container-recorded timecodes.

The decoder implements the conventional 80-bit forward time address and
biphase-mark waveform defined in [SMPTE ST 12-1:2014, §9.2–9.3](https://pub.smpte.org/pub/st12-1/st0012-1-2014.pdf).
No external decoder service, model, music, proxy, or synthesized timing
substitution participates. The implementation is independent and deliberately
limited to an explicit professional profile.

## Inspect a real source first

```json
{"asset_id":"asset12","channel":1,"fps_num":30000,"fps_den":1001,
 "drop_frame":true,"start_sample":0,"sample_count":96000,"return_words":true}
```

`inspect_ltc` is read-only. Register and `pin_original_media` the original
before using it. The caller must specify 0-based native audio channel (0–7),
canonical LTC rational rate and drop-frame flag. Supported word rates are
24/1, 25/1, 30/1, 24000/1001 and 30000/1001; drop-frame is only 30000/1001.
High-rate paired-field, reverse, other label systems, automatic rate guessing,
date/user-bit interpretation and ambiguous clock runs are not supported.

One source audio stream must be native uncompressed PCM signed 16/24/32-bit or
float32 (LE/BE), exactly 48,000 samples/second and 1–8 channels. The actual
media/audio/video origin must be unambiguously zero. Bounded FFprobe packet
metadata must prove every selected prefix packet's rational start, integral
native sample extent, continuity (no gaps, overlap, skip/discard/side data),
and byte count equal to real PCM sample count × channels × sample width.
This includes the physical source prefix required by the selected read. The
channel is then extracted from source zero by exact integer sample trimming
and channel selection, converted to float solely for amplitude/edge analysis,
with **no seek-based phase reset, downmix, resampling, EQ, loudness or effects**.
The decoded interval must contain the exact requested sample count; the source
full byte identity is checked before/after. Ambiguous PCM clocks, shifted
origins and insufficient samples are refused instead of inventing a timeline
measurement.

A requested read contains 24,000…2,880,000 native samples (0.5–60 s; default
480,000) within a one-hour exact-prefix verification bound and bounded packet
count/capture/decode limits. The finite waveform's robust two-level estimate
and hysteretic transitions recover an integer recorded sample edge, allowing
polarity inversion and DC shift without treating arbitrary noise as timecode.
Biphase bit periods, forward sync pattern, BCD time address, legal drop-frame
labels and consecutive exact codeword continuity are checked. Stable output
needs at least eight consecutive valid words covering at least 70% of the
selected interval; discontinuities or competing valid runs, wrong declared
clock/drop and broken modulation are refused. Optional full `codewords` output
contains actual recovered original-source `codeword_start_sample` and
half-open end sample for each native word, not rounded video frame numbers.
The optional polarity parity status is evidence, not a universal mandatory
flag; user bits are not interpreted.

A robust median phase intercept is expressed as rational 48 kHz samples,
against the declared rational LTC word clock. `max_phase_residual_samples` and
`measured_clock_drift_ppm` report the observed clock stability. The read-only
inspector can expose an unstable decoded clock; `sample_stable` requires a
maximum phase residual ≤2 recorded samples. This is a conservative constant
clock admission threshold, not a calibrated probability or claim that analog
signal delay is physically zero. No missing transitions are interpolated or
synthesized. Integer edge sample is the first recorded sample crossing the
recovered center, confirmed by hysteresis; no analog sub-sample precision is
claimed.

## Synchronize independent dailies

```json
{"clip_ids":["clipA","clipB"],"channels":[1,0],
 "signal_delay_samples":[0,20],"fps_num":30000,"fps_den":1001,
 "drop_frame":true,"analysis_samples":96000,"anchor_sample":48000,
 "dry_run":true}
```

`sync_ltc_clips` measures 2–16 explicitly selected independent normal forward
1x top-level media clips at their exact source in-point sample, for the
selected analysis window (or the clip's remaining duration if shorter). All
sources must carry the same declared LTC word rate/mode, independently verified
native PCM, actual same-day compatible timecode and a stable measured run.
Every clip explicitly assigns the native channel containing LTC and its known
relative signal delay in native 48k integer samples, in −48,000…48,000. Positive
delay means the recorded codeword edge arrived later than the calibrated
physical reference. A supplied zero explicitly assumes no differential delay;
it is not an automatically measured cable/camera latency. The original clip's
source in-point must be on the native integer sample lattice; true fractional
sample values are refused, not snapped. Muted or sound-only camera-independent
sources still use real selected source clock evidence.

For a codeword frame count `N`, rate `num/den`, sample clock 48,000 and observed
recording edge `S`, the recovered continuous phase is represented by
`S*num − N*48000*den`. Placement compares exact rational source-in coordinates
against the common measured phase (adjusted by explicitly supplied delay),
rounding each nonnegative relative placement **once** onto the 48 kHz lattice.
The report includes signed rational placement-rounding residual, exact
start samples, nearest project picture-frame index and its residual. The
project fps is independent of LTC rate: no assumption that a camera's actual
picture was genlocked to the audio signal is made. The earliest selected
source is anchored at `anchor_sample`, or the nearest sample of the first
selected clip's current start when omitted. Source in-points, durations,
identities and all other authored clip settings are retained.

`dry_run:true` performs actual complete source verification/analysis and
checks proposed geometry but updates neither project nor history. `dry_run:false`
(default) commits all positions at once, in one undoable transaction only
after re-verifying the selected full original identities. Locked/linked takes,
unsupported source timing, grade/dependency binding, multicam-managed clips,
independent overlap with other material on the same track, source changes or
resource limit violations are refused; put isolated takes on separate tracks
first. Already linked A/V members must be unlinked or use their dedicated
linked edit workflow rather than silently modifying one member.

Unstable drift, any midnight rollover within the measured window or >12h
span of source timecode estimates is rejected for automatic sync. The tool
cannot infer recording date/jam history or actual sensor exposure/video
phase from LTC or identify different days with identical labels. It does not
resample drifting recorders, force genlock, alter LTC audio channel routing or
silence the LTC track, or verify stability outside the measured windows.
Review actual picture and mute/remove the LTC feed before program mix/export.

## Proof and acceptance

`native_ltc` uses an independent authored BMC PCM generator based on the
standard time address and modulation rules, including actual 29.97 drop-frame
minute transition `00:00:59;29` → `00:01:00;02`, different recording phases,
channel order, polarity, DC offset and deterministic non-LTC noise. One source
is genuine H.264 camera MOV with native stereo PCM and another a distinct
original WAV. The inspector must recover **exact authored integer sample
edges** and legal label progression. The known calibrated offset is exactly
−93 samples; record starts at requested anchor 48,000 and 48,093 while source
in-points 48 and 240 samples remain unchanged. Test covers actual drift,
wrong drop flag, wrong/native sample rate, noise, multiple conflicting
codeword runs, actual PTS packet gap, missing explicit calibration, same-stat
changed original, dry-run/undo and atomic no-mutation refusal. The minimal
decoder source can separately be exercised against an independently authored
PCM oracle without compiling the rest of Kimo; that isolated proof does not
claim full integrated engine acceptance. No throughput or industry-parity
claim is inferred from these bounded fixtures.

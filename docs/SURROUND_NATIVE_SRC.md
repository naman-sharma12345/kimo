# Native surround sample-rate conform

An authored or one-shot native 5.1 route can ingest declared discrete
lossless PCM/FLAC at supported acquisition/sample rates, while the graph
clock and delivery remain **48 kHz, FL FR FC LFE SL SR**. This is useful
for high-rate production recordings and source music/effects mixes at
44.1 kHz, without first flattening or upmixing them.

Supported source grids (Hz):
8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000,
88200, 96000, 176400, 192000, 352800, 384000. Native channels and
5.1/5.1(side) layout must be declared; accepted lossless codecs remain
PCM s16le/s24le/s32le/f32le and FLAC. Other rates, lossy audio, ambiguous
layouts or coarse source timestamp clocks still fail explicitly.
Stereo-mix routes keep their separate historical decode/mix behaviour.
Native-route external stereo inserts, time remaps and non-unity speed
remain expressly unsupported, unrelated to sample-rate conversion.

Processing order:

1. Decode from actual media origin at its **native sample rate**, preserving
   stream origins and filling/dropping source timestamp discontinuities
   on a sample-accurate native clock. For non-48k sources the hard
   correction tolerance is a quarter native sample, not a fixed 10 µs
   which could miss one 192/384 kHz sample. The stream time base must
   describe the native sample lattice exactly. No time stretch to correct drift.
2. For non-48 kHz input, use FFmpeg's built-in
   [libswresample SWR rational resampler](https://www.ffmpeg.org/ffmpeg-resampler.html),
   with filter_size=128 (effective length scales for downsampling),
   Kaiser beta=10, cutoff=0.95, exact rational phase counts, and double
   internal precision. For each supported rate the exact phase count fits
   the explicitly bounded phase table. No depending on an optional
   non-native engine and no approximate phase-bank fallback. Convert
   to float32 only at the bus ingress. The 48 kHz path retains its old
   exact alignment/trim chain, with no extra rate conversion.
3. Trim **after** continuous, delay-compensated rate conversion using exact
   48 kHz sample indices. A timeline/source crop is identical to the
   equivalent slice of the full conform. Source-interval decode must cover
   the requested extent, or it fails. Bandlimited interpolation around an
   actual discontinuity is intentional; the discontinuity is aligned in
   the native domain before filtering.
4. Apply existing scalar clip/track envelopes, routing, submix DSP, common
   master and optional measured delivery. Print exact PCM24 master or
   preserved float32 taps. No replacement of a successful prior output
   on unsupported decode, deadline or output failure.

The successful response (and stem manifest) identifies non-48 kHz source
rates actually conformed, target rate, method, filter parameter, rational
phase policy and processing precision. This is transparent high-quality
libswresample configuration, not a claim of independently certified SRC.

Validation: actual PCM24 sources and FFmpeg float32 output; 32/44.1/88.2/96/192
kHz tests verify 10/19 kHz passband, 22 kHz image/alias suppression,
absolute impulse location, DC stability, byte-identical cropped/source-trim
conform, and comparison of a real 96 kHz timestamp hole (including a single
native sample gap), delayed 96 kHz MOV audio relative to picture, and a
one-sample 192 kHz hole to manually aligned
native sources. Local FFmpeg smoke passed all 15 supported source grids
with exact target count and impulse position. Independent FFmpeg checks measured passband error below 0.0001 dB and 26 kHz alias rejection
around −117 dB on these deterministic fixtures, not a blanket guarantee for
every possible frequency, signal, rate or FFmpeg build.

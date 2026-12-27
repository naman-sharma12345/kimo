# Actual source presentation clock for exact reverse sound

The explicit schema-17 `set_time_mode(mode="reverse", picture_clock="half_open")`
profile reverses the complete half-open native 48 kHz timeline interval, not
merely the audio packets in decoder arrival order. When an actual original
soundstream has a delayed beginning or timestamp discontinuity, the exact
stereo profile first aligns its **native source-sample lattice** (hard fill or
drop on discontinuities), then performs rational-conformed 48 kHz conversion
when needed, then trims the exact source interval and reverses its samples.
The native discrete surround tape path already uses this source-origin
alignment; the stereo exact picture-linked path now obeys the same clock
contract. Historical non-opted-in reverse/analytic playback is unchanged.

An audible exact half-open picture reverse requires a sample-accurate native
audio timebase: denominator must be an integer multiple of the timebase
numerator times the native sample rate, between 8 and 384 kHz, with no more
than 4096 exact rational conversion phases to 48 kHz. A coarser container
clock cannot establish a one-sample gap, so the exact profile refuses such
sound rather than silently moving it against the picture. Conform to a
sample-clock lossless source or explicitly mute/replace the audio first.
This is a source timing contract, not a claim of lossless downmix of arbitrary
multi-channel audio; the independent native surround route remains available.

Regression: `reverse_picture_audio_pts` generates a real NUT picture+stereo
PCM stream containing an actual 4,800-sample timestamp hole. Without
hard alignment, FFmpeg can return the full requested 38,400 samples while
sliding markers after the gap 4,800 samples early. The regression compares
all actual reversed PCM samples to an independent media-relative marker
oracle, including after a real reverse-aware split. No new project schema
or default playback change.

# Learned noise-print restoration

The offline authored surround graph supports an explicit noise-print
spectral restoration insert. Select an interval in the stage's input
containing **only the stationary noise you want to reduce**, then use the
same learned profile for the whole programme. This differs from the
existing automatic per-clip/stereo denoise processors and does not infer
voices, invent audio, separate sources, or remove arbitrary interruptions.

```json
{
  "kind": "noise_restore",
  "noise_start_sample": "24000",
  "noise_end_sample": "48000",
  "fft_size": 2048,
  "strength": 1,
  "max_reduction_db": 18,
  "oversubtract_db": 3,
  "smoothing_ms": 25,
  "profile_speakers": ["FL", "FR", "FC", "SL", "SR"]
}
```

Insert on a route, named submix or master, in the desired order relative
to FIR filters and dynamics. The learning interval is measured **at this
insert's actual input** (including earlier inserts and routing), on the
absolute 48 kHz programme clock. It is not a raw source clip in-point.
The original media is unchanged. Decimal strings are accepted for exact
large sample positions, and retained for positions exceeding the default
generic numeric argument limit. Choose clean room tone or an isolated
stationary hiss/fan interval. If this interval contains wanted material,
that material can be attenuated too; there is no classifier claiming to
identify it automatically.

| Control | Allowed | Default |
| --- | --- | --- |
| noise_start_sample / noise_end_sample | explicit half-open sample interval; ≥8 complete FFT windows, ≤30 s | required |
| fft_size | 512, 1024, 2048, 4096, 8192 | 2048 |
| strength | 0…1 (linear mix toward the spectral mask) | 1 |
| max_reduction_db | 0…36 (gain floor) | 18 |
| oversubtract_db | −6…12 (noise power estimate multiplier) | 3 |
| smoothing_ms | 0…500 (time constant for increasing attenuation) | 25 |
| profile_speakers | 1–6 unique names | FL FR FC SL SR |

Every profile uses complete Hann-weighted STFT windows at quarter-window
hop. Average per-bin power, over selected speakers and windows, forms the
noise print. The same selected speakers estimate each programme window's
power. Adjacent-bin [0.25,0.5,0.25] power averaging stabilizes the estimate.
With programme power P and measured noise power Q, the requested gain is
a bounded square root of max(0,1−Q×10^(oversubtract_db/10)/P), with the
specified attenuation floor. Bins with zero estimated noise use unity.
Strength interpolates from unity; the mask opens immediately for increased
signal and smooths toward stronger suppression on the named time constant.
This is stationary-noise spectral subtraction, in the tradition of
[Boll, IEEE 1979](https://ieeexplore.ieee.org/document/1163209), not an exact
implementation of that paper or an AI speech enhancer.

The **same real nonnegative symmetric spectral gain** multiplies all six
speaker FFTs, retaining their relative phases within each spectral
window and proportional channel relationships, including polarity.
LFE can explicitly contribute to the profile; it does not drive the
default mask, but receives the common gain. This trades away independent
noise removal on individual speakers in favor of stable spatial balance.
Time-varying spectral processing can still alter waveforms and transients;
no claim of an ideal phase-invariant filter for every input is made.

Offline weighted overlap-add uses sqrt-periodic-Hann analysis/synthesis,
four overlapping windows, f64 FFT processing and actual window-product
normalization. The windows start before programme origin with zeros and
continue through the end; output has exactly the programme sample count,
with no block or FFT delay added. A crop learns the full authored profile
and reuses the same absolute window/smoothing lattice. Strength=0 or
max_reduction_db=0 is a bit-exact dry bypass. With restoration enabled, an
empty, silent, missing or out-of-programme profile refuses the print rather
than guessing a floor or quietly using another effect. Fixed FFT/hop buffers
are session-budgeted, and PCM spools stream on disk through the existing
transactional master/stem publication paths. Project reader schema 9
is required for the new insert; unchanged graphs keep their earlier gate.

Verification: deterministic stationary-noise and independent clean-tone
and impulse fixtures, measured noise RMS and residual SNR improvement,
tone amplitude, coherent six-channel polarity, unity-mask reconstruction
at short/odd programme lengths, exact full/cropped float taps and reload,
and old master preservation on invalid profile. The measured synthetic
result is not a general intelligibility, dialogue-recovery or listening
quality claim. Noise that changes rapidly, overlaps wanted sound in the
profile, or shares its spectrum can produce artifacts; use a conservative
reduction and listen to the actual material.

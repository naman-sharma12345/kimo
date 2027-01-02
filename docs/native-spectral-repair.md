# Editable absolute-record spectral repair brush

Kimo's discrete 5.1 print graph now supports a typed, persisted
`spectral_repair` insert on a route, named submix, or final master.
This is a localized, nondestructive spectrogram repair tool rather
than another learned stationary noise print. It can follow a moving
whine across time and frequency, attenuate a narrow harmonic or
short interference, and leave unrelated time/support and unselected
speaker samples unchanged at the insert's own input/output.
The user identifies the interference: there is no source separation,
inferred mask, generative inpainting, or original-signal claim.

## Authoring

Use `set_surround_mix` with a saved, explicitly routed, fully pinned
audio-only graph. The spectral insert is editable and survives normal
undo/redo and project save/reload (minimum schema 35). Example:

```json
{
  "kind": "spectral_repair",
  "fft_size": 2048,
  "linked_speakers": ["FL", "FR"],
  "strokes": [
    {
      "keys": [
        {"sample": 22976, "low_hz": 3200.0, "high_hz": 3700.0},
        {"sample": 63024, "low_hz": 5400.0, "high_hz": 5900.0}
      ],
      "time_feather_samples": 2048,
      "frequency_feather_hz": 128.0,
      "attenuation_db": 46.0
    }
  ]
}
```

A key is an **absolute programme record sample at 48 kHz**, not
a clip-local position, time in seconds, BWF reference, or source
sample. Explicit long decimal-string keys use the existing exact
sample-clock serde. Ordinary ripple, trim or source edits do not
implicitly attach/move this brush: adjust its reviewed keys when
needed. Key boundaries interpolate linearly in frequency; the
first/last key hold over only the temporal feather beyond the
stroke core. The spectral support is bounded by the entire active
FFT windows, not just the brush center interval. Full-programme
rendering supplies the same history for cropped exports and
compensates offline window delay without shifting a sample.

Admitted FFT sizes are 1024, 2048, 4096, 8192; hop = N/4. Choose one
to six unique linked physical bed speakers. Each insert admits
1–32 strokes and each stroke 2–64 strictly ordered keys. Its core
time spans at least one hop and core frequency width at least one
bin. Time feather >= hop (up to 96,000 samples), frequency feather
>= one FFT bin (up to 6,000 Hz), attenuation 0 (neutral) or
0.1–60 dB. Core frequency bounds are finite within 0–24,000 Hz.
Core time keys must be within the complete programme; feather and
window support at programme boundaries use explicit zero context.
No reordered or malformed keys are silently repaired. The complete
graph is limited to eight such inserts, bounded active-window and
aggregate FFT/bin work, and a 30-minute full programme.

## Physically meaningful delta WOLA

See J.O. Smith, *Spectral Audio Signal Processing*, the author-hosted
[weighted overlap-add explanation](https://www.dsprelated.com/freebooks/sasp/Weighted_Overlap_Add.html),
and [SciPy's STFT/dual-window reference](https://docs.scipy.org/doc/scipy/tutorial/signal.html).

Kimo uses a periodic square-root Hann analysis/synthesis window with
four overlapping hops. For each centre and symmetric real-frequency
bin, the attenuation is the maximum of all stroke dB values times
their raised-cosine temporal/frequency envelope. Max-union means
overlapping identical strokes do not accidentally double attenuation,
and order does not change the result. Selected speakers receive one
identical real, nonnegative gain at a given time-frequency coefficient:
the insert applies no differential spectral phase rotation or channel
permutation. Unselected speakers remain unchanged.

Analyze the actual input window, multiply its complex spectrum by
`10^(-attenuation_db/20) - 1` (computed with expm1), inverse-transform
that **residual** and weight by the synthesis window. Sum each
residual in f64 and divide by the actual sum of squared windows.
Add the result to the original sample once, then round once to
FLOAT32. Zero masks need no FFT and a zero residual passes its
original word directly, including signed zero. Samples outside the
union of nonzero-mask window supports are therefore bit-exact at the
insert, not merely close after a full inverse-STFT round trip.
This is spectral attenuation, not recovery of sound in the removed
band or a guarantee that an unrelated component sharing that band
will remain untouched. Other authored graph stages may legitimately
change their own samples.

## Verified direct-source rendering

The supported new profile is a saved graph delivered via the actual
`export_surround_float_master`, `export_surround_master` or
`export_surround_stems` direct native print paths. Outputs are
create-only; no one-shot routes, overwrite or unaccounted audio via
`allow_unrouted:true`. Other workflows that have not implemented this
spectral processing/verification must refuse rather than produce a
silent unprocessed substitute.

All graph-routed tracks, including muted/sidechain routes and allowed
convolution IRs, require complete original-media pins and matching
dependency records, direct audio-only local WAVE, no proxies/nested
sources, no legacy clip/track insert or built-in pitch, highpass/lowpass, denoise,
compression, echo, speech leveling or pan; no linked/J/L, retime or
other clock override. Every authored source/record start, duration
and end must be an exact 48 kHz sample edge. Exact actual
48 kHz native PCM16/24/32 or IEEE FLOAT32 RIFF/RF64 is checked from
the immutable copy before any decoding. Native six-channel routes
require declared 5.1/5.1(side) channel mask, stereo ingress requires
actual mono or stereo, convolution IRs remain explicit. Bounded
regular-source handles, per-asset/aggregate source byte limits,
actual WAVE headers/sample count, float finiteness and supported
structural metadata are verified. Every required half-open clip source
window must fit the *actual* verified physical sample count, not the
asset duration estimate. Stereo/mono ingress uses an exact integer
FFmpeg sample atrim and refuses a decoded count mismatch instead of
legacy fractional trimming or source-short zero padding.

The spectral-only render makes private complete hash-checked
snapshots of every participating pinned source, then temporarily
clones the project with those local snapshot paths and their
matching dependency identities. All processing uses the copies;
the live project remains untouched. Every copied source and live
reviewed path/complete pin is rehashed immediately before actual
new-file publication. A same-stat source mutation, malformed clock,
unsupported metadata, or competing output cannot publish an
incorrect deliverable or clobber an old file. The render audit names
actual source pin identities, and each authored stage's conservative
complete active-window support on the programme clock.

## Independent proof

The native proof `tests/surround_spectral_repair_stdio.py` writes
original nonmusical 48k technical diagnostic formant-like partials,
a moving narrowband chirp interference and a separate static
interference interval. It independently authors real six-channel
RF64 and stereo RIFF PCM24 input, including nonzero exact native and stereo source in-points distinct
from record clock and an exact linked FL/FR scaled pair. It checks
all unaffected output sample words, complete native FLOAT32 FFmpeg
decode, heldout signal-to-distortion improvement, protection of
unrelated frequency components, order/route/submix/master/crop
identity, undo/redo, save/reload schema and direct native PCM24
delivery and stem taps.

Optional proof command (actual binary, NumPy/SciPy, FFmpeg/Pillow,
Linux actual inotify race checks):

```sh
KIMO_VERIFY_SPECTRAL_REFERENCE=1 KIMO_VERIFY_SPECTRAL_RACE=1 \
  python3 tools/validation/surround_spectral_repair_panel.py \
  /absolute/kimo-mcp /new/absolute/evidence-directory
```

The independent SciPy oracle directly constructs every full complex
FFT window and its own symmetric gain arrays and sample-aligned
overlap-add normalization; it never reuses the native RustFFT
implementation. The actual native output is compared over the whole
programme, exact-word counts and maximum numeric discrepancy are
reported, and all unselected/outside support words must be bit-exact.
The measured before/after spectrogram panel is computed from actual
native files, not a generated illustration. The fixture is technical,
not a protected song or an actual subjective speech restoration claim.

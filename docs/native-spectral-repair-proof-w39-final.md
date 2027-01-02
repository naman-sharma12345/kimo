# W39 editable spectral repair: final native candidate proof

Fresh complete native verification passed on production candidate
`85446459b462`, complete executable SHA-256
`1ab2c6c88c0768a0e5a35050e6cc2d97dfc154f99217ac428681d73b8497b063`.
Independently authored real 48 kHz six-channel PCM24 RF64 and stereo
PCM24 RIFF direct audio original fixtures contained original,
nonmusical diagnostic low-band partials, a moving narrowband chirp
interference and a separate static interference burst. Both sources
were exactly pinned, independently copied and verified in the private
native spectral render stage. Neither the withheld clean reference
nor an inferred noise profile was supplied to Kimo.

The final profile includes the stricter source-admission patch:
nonzero exact native and stereo source in-points (the stereo sentinel
is one 48 kHz sample before the actual clip), integer sample trimming,
verified physical source half-open extents, exact record/source lattice,
and refusal of unsupported legacy built-in DSP, proxy/nested/linked
J/L inputs. The source-safety and output guarantees are for the native
direct spectral graph print, not arbitrary legacy audio exports.

## Actual independent signal proof

| Verified property | Actual final result |
|---|---|
| Full native programme | 96,000 frames / 2 seconds, 48 kHz, six discrete physical speakers |
| Actual FLOAT32 PCM payload | 2,304,000 bytes, whole byte-for-byte FFmpeg decode |
| Complete independent SciPy complex FFT oracle | All 576,000 FLOAT32 samples bit-identical; max linear discrepancy 0 |
| Unaffected sample words | 450,048 bit-exact vs actual dry source mix |
| Selected speakers outside active support | 66,048 exact sample words |
| Actual changed words inside support | 123,660 |
| Absolute active WOLA window centres | 117 |
| Actual conservative sample support | [19,968, 82,944), 62,976 programme samples |
| Linked FL/FR exact half-scale relationship | Zero linear error |
| Heldout full-sample diagnostic error reduction | +47.370318943040495 dB SDR improvement |
| Protected three-band maximum tone gain discrepancy | 0.00007163455507933967 dB |
| Actual direct PCM24 delivery | 1,728,000 bytes exact independently signed nearest-ties-away quantization and FFmpeg decode |
| Graph operation and PCM consistency | Same complete output for route/submix/master insert, reordered strokes, save/reload and exact crop; undo/redo preserve authored graph |
| Actual stem output | Entire master-input FLOAT32 stem equals complete verified native final output |
| Actual project difference and refusal | Graph-only edit `identical:false` with `audio_graph_changes.spectral_repair:true`; legacy differing spectral merge and generic audio-omitting delivery refused |
| Source/transactional safety | All 23 refusals passed, including both genuine late same-stat source and competing destination races; actual 1919-frame pinned stereo and native 5.1 source refusing 1920-frame authored extent; fractional source/record and unsupported built-in highpass/pitch |
| Actual sample identity of final/first candidate | Restored payload SHA-256 identical: `301dcd543c8400871020fa49c5f90363eb3045ee0cf71bfb47898f2ed7607a4d` |

The independent full complex SciPy FFT oracle (NumPy 2.3.5,
SciPy 1.17.0) uses explicit zero-padded full complex frequency
windows, independent time/frequency masks and actual sample overlap
normalization. It does not call native RustFFT or reuse the native
delta accumulator. FFmpeg 7.1.6 independently decoded the complete
actual native FLOAT32 and PCM24 payloads. The measured panel shows
the original and actual repaired spectrograms at a fixed display
scale, with the brush core outlines drawn only for explanation.

## Persisted schema protection

The final actual saved project is schema35 and the current exact
native reader refused a copy whose declared header was lowered to
schema34, then reloaded the correct saved project with identical
full PCM. Independently, during the first integrated native proof
the actual previously accepted W38 executable `884e575faa57`
(executable SHA-256
`b4c0837adc08862734f2e6613538875f3abdbd562683d310dd3b0523950e68d1`)
refused the actual W39 saved schema35 project from candidate
`848b884328f0` with the explicit reason that its supported schema
was 34, keeping its live project unchanged. This prior actual
old-reader receipt was reverified against its original project
hash and copied unchanged to the final evidence directory; the
retired old binary was not rerun on the final file.

## Retained evidence

`w39-spectral-repair-85446459b462/` retains both actual reviewed
source files, withheld independent synthetic reference, actual dry
and all native spectral rendered outputs/PCM24/stems/crop, saved
project and refused-source fixtures, complete measurements,
visually reviewed actual spectrogram panel and prior old-reader
refusal receipt.

- Restored actual WAVE file SHA-256
  `1f38e1be5ff404885f9e0a8d1c22327cc1199228eaad752661c8ba7d9529805e`.
- Actual final saved spectral project SHA-256
  `7be16fa5c33f685b3010134dc68de53172d9e46215abf578c318748e71c05568`.
- `metrics.json` SHA-256
  `8e980f9ecf368eea91dc6abecf0e46a4945e1ac2ab60166550b0c74772e7e56c`.
- `native-spectral-repair-proof.png` (1600×1040) SHA-256
  `3505a9b136c6769263b695c9bed4ad5dbb835af962a3729a67a2d60b94379be9`.
- `prior-w38-old-reader-refusal.json` SHA-256
  `66e5e4a4b78a92369b5650eef93f89f58fa21e7923acf34ef1a844df67705eb5`.

This proves the bounded explicit nondestructive time-frequency
attenuation workflow and native source/output integrity on the
specified nonmusical technical fixture. It is not automatic speech
or music separation, restoration of unobserved source identity,
subjective listening assessment, general RX or Adobe superiority,
or product-wide certification. See
[the profile and reproduction instructions](native-spectral-repair.md).

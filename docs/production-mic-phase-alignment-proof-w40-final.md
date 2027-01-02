# W40 production microphone phase alignment: final native proof

Fresh complete actual native verification passed on production
candidate `4be3f55eb6d4`, executable SHA-256
`b975b2c346661f3f22439c4c19679e248af983324fbf3d4bee8b7bb1445a83ee`.
The independent fixtures are four-column PCM24 native production
BWF RIFF (48 kHz) and RF64 (96 kHz), with explicit noninterleave-order
physical/recorder iXML identities. Both contain original nonmusical
inharmonic broadband engineering signals with independently known
fractional delay, gain and polarity. Reference and pass-through
microphones have no processing. Two independent calibration and two
heldout windows have disjoint full lag/interpolator support.

| Verified property | Actual final result |
|---|---|
| Exact native output extent | Eight mono FLOAT32 BWFs, four per rate, 12,288 samples each, crop start 401 |
| Whole actual native sample-word payload | 393,216 bytes, every byte equal to independently decoded FFmpeg FLOAT32 |
| Reference and pass-through | 49,152 FLOAT32 words bit-exact PCM24/2^23, no shift/gain |
| Processed targets | 49,152 FLOAT32 words bit-exact independent full direct sinc oracle |
| Maximum independent waveform discrepancy | 0 |
| Maximum independent all-candidate correlation discrepancy | 6.217248937900877e-15 |
| Physical 1 / recorder 2 | Exactly +864 q256 (+3.375 native samples), polarity preserved |
| Physical 4 / recorder 6 | Exactly -1952 q256 (-7.625 native samples), explicit approved inversion |
| Reference / pass-through identities | Physical 3 / recorder 9 and physical 2 / recorder 4 |
| All calibration/heldout lag agreement | Zero q256 disagreement, both rates, both targets |
| Actual corrected heldout waveform correlation | +0.16639697908848428 → +0.9999999999800583 and +0.0928099745937699 → +0.9999999999799286 |
| Known-delay technical waveform error reduction | +103.2244579774148 and +103.57420277091195 dB |
| Derived native BWF time references | 640000524 at 48 kHz; 4294967687 at 96 kHz, exact source reference + 401 native samples |
| Source reuse and safety | 14 expected refusals, genuine same-stat late source mutation and competing destination preserved, original source and live project unchanged |

The independent full direct NumPy 2.3.5 sample-matrix oracle
compares every coarse candidate and all 513 fractional candidates
around each admitted integer peak, directly evaluating the
finite 130-tap normalized sinc interpolator rather than native
Gram prefix products. The independent FFmpeg 7.1.6 decode compares
entire actual output audio (not spot checks or hashes alone).

Invalid physical/recorder identity, duplicate channel, wrong
full-file SHA, insufficient real source handles on either side,
overlapping expanded calibration/heldout supports, unapproved
polarity inversion, time-varying delay, ambiguous periodic peaks,
insufficient non-DC signal, same-stat changed source, pre-existing
destination and actual late source/destination races were refused.
The actual aligned artifact manifests retain the reviewed iXML
identity and source clock without copying misleading original
PCM24 iXML or stale UMID/loudness onto derived IEEE FLOAT32 media.
The derived files use no amplitude normalization, hidden clock
retiming, output sample rate conversion or invented acoustic EQ.

## Evidence

`w40-mic-phase-alignment-4be3f55eb6d4/` retains the actual source
BWFs, all actual aligned output BWFs, manifest and invalid-input
fixtures for both native clocks, plus complete measured metrics
and a visually inspected actual-output waveform panel.

- `metrics.json` SHA-256
  `c2b4f1169c7b939cf76eda94776d5a24d1aaca6b82e619737616fd84be7bdbed`.
- `native-mic-phase-alignment-proof.png` (1560×1040) SHA-256
  `072dbaa9f98993d09eed1912fbb3731bdd366e3e0fe8c42b576efd05cb316605`.
- 48 kHz actual alignment manifest SHA-256
  `1deb2c14a60fb2de66b4e2a873f93b5f4cf6c1c76d550b996fbf5b74e3e6b299`.
- 96 kHz actual alignment manifest SHA-256
  `ff975f66aa7f027b6b4e206590f3eb82b83f768f585df0c54817c015d6e54ef7`.

The numerical improvement refers solely to the independently
known rigorous fixed-delay engineering fixture; it is not
an estimate of real-dialogue subjective quality, automatic
alignment of moving unrelated microphones, room correction,
recorder drift, reconstruction of unobserved original signal,
or a general competitor certification. The panel's reference
curve is scaled only for display against known fixture gain.
See [the profile and reproduction instructions](production-mic-phase-alignment.md).

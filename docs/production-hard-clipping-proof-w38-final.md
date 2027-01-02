# W38 native production hard-clipping restoration: final candidate proof

Fresh complete native verification passed using the W38 production
candidate `ecd1674e2f37`, complete executable SHA-256
`c93ff830a693d3d6395454b41bdc9bb0e06690bcea8aa1642767e074fe724bf4`.
The independent fixtures were actual separately authored nonmusical
technical PCM24 recorder RIFF/BWF at 48 kHz and RF64/BWF at 96 kHz,
with out-of-order actual iXML mic identities. Exact clean waveform
references were withheld from Kimo. Both signs of asymmetric hard
clipping, genuinely coupled plateau groups, a pass-through channel,
and individually binding reconstruction headroom were exercised.
No historical or protected music was used.

| Verified property | Actual final result |
|---|---|
| Actual 48 kHz derived mono FLOAT32 payload | 145,116 bytes |
| Actual 96 kHz derived mono FLOAT32 payload | 289,116 bytes |
| All actual complete FLOAT32 output payloads | 434,232 bytes byte-exact with whole independent FFmpeg decode |
| Non-admitted signed PCM24 words | 106,902 exactly preserved as FLOAT32 values |
| Explicit admitted clipped samples | 1,656 (552 at 48 kHz, 1,104 at 96 kHz) |
| Independent dense SciPy BVLS | 1,656/1,656 reconstructed FLOAT32 words bit-identical, maximum linear error 0 |
| Audited optimizer KKT maximum absolute residual | 2.664535259100376e-15 |
| Actual rounded FLOAT32 projected KKT (independent five-point stencil) | 7.152557373046875e-7 |
| Genuine coupled groups / independently active bounds | 4 groups / 19 binding constraints |
| Actual recovered over-unity FLOAT32 words | 694, in declared 1.5 reconstruction ceiling |
| Native BWF metadata | Exact sample count/rate/native reference and actual physical-to-recorder mapping, source iXML provenance; stale derived UMID/loudness cleared |
| Refusal and safety cases | All 16 refused, including live post-copy same-stat source mutation and competing destination creation preserving its sentinel |
| Source/project | Actual original source bytes unchanged after restoration and no live project mutation |

Actual heldout full-sample signal-to-distortion improvement, relative
to the deliberately clipped fixture:

| Native rate | Physical mic / recorder input | Admitted samples | Changed FLOAT32 words | Improvement (dB) |
|---|---|---:|---:|---:|
| 48 kHz | 3 / 9 | 289 | 285 | +13.666851 |
| 48 kHz | 1 / 2 | 263 | 258 | +19.945239 |
| 96 kHz | 3 / 9 | 583 | 580 | +15.845112 |
| 96 kHz | 1 / 2 | 521 | 516 | +20.339215 |

The independent reference used SciPy 1.17.0 dense bounded-variable
least squares and NumPy 2.3.5, independent full sample equations and
actual FFmpeg 7.1.6 FLOAT32 decoding. It does not reuse Kimo's banded
active-set solver. Complete actual output manifests reproduce the
first integrated candidate bit-for-bit. An optimizer's solution to
the reviewed mathematical model is not the missing original signal.
These are fixture-specific measured gains, not subjective quality,
arbitrary speech reconstruction, automatic clipping detection or a
product-wide restoration certification.

The retained evidence directory
`w38-hard-clipping-ecd1674e2f37/` contains actual 48/96 kHz original
PCM24 BWFs, actual derived mono FLOAT32 BWF packages, independent
heldout clean technical fixture data, the complete native proof
measurements, and the visually checked 1560×1000 measured panel.

- 48 kHz actual package manifest SHA-256
  `6ad5cb85501aba31719ea37a5ce8b148950fb87aa502f171600b16769eab85d9`.
- 96 kHz actual package manifest SHA-256
  `1a9f5da2aaf2f54bb071a79ddc2254ec1f8e7cb113710ed7ff7c876a9988c800`.
- `metrics.json` SHA-256
  `e5168b6c9a4ae527fd0db644c13be402a76b7d2e6927e79ebbf533b25f1a6dcb`.
- `native-hard-clipping-proof.png` SHA-256
  `0b153b92b9d2ae65286244bcd0e1528fd7d5c21d2fffdf3be014f162cf038042`.

See [the native profile and reproduction command](production-hard-clipping-restoration.md).

# W37 shared-gain localization mastering: final native candidate proof

Fresh end-to-end native verification passed using W37 production candidate
`b08da3a87071`, complete executable SHA-256
`6af0832ec9dd74814bdac40ea9397870bdd2b230ba2ff1f08326dd76e757a500`.
An independently generated four-second original **nonmusical technical**
signal/impulse fixture produced actual W32 stem reels and W33 localized
FLOAT32 RF64 outputs on that same binary. The original recorder source
files were moved offline before mastering. The same reviewed source
package was then mastered to both RIFF and RF64 PCM24.

## Complete independent measurements

| Verified fact | Actual result |
|---|---|
| Exact source/record clock | 192,000 samples at 48 kHz; same role/layout BWF time reference and record interval |
| Actual output extent | 27,648,000 PCM24 bytes per container, 55,296,000 combined |
| Exact words | Every signed PCM24 word equals independent FLOAT32 source × shared gain, nearest ties away; whole independent FFmpeg s24le decode equals each actual WAVE data payload |
| Layout metadata | Stereo FL/FR, 5.1(side) and 7.1 with actual speaker masks, BWF reference, WAVE_EXTENSIBLE PCM24 and exact RF64 ds64 counts |
| Complete unquantized feasible regions | Independent combined gate-boundary enumeration agrees with chosen interval and maximum width (one common feasible region per layout in this fixture) |
| Actual loudness | Independent SciPy 48 kHz K-weight cascade and full 400 ms / 100 ms gating agree to 7.105427357601002e-15 LU maximum |
| Independent mature meter | libebur128 1.2.6 with explicit nominal speaker labels agrees to 6.053824108676054e-12 LU maximum |
| Actual estimated true peak | Direct finite four-phase reconstruction + original sample peaks agrees with every native speaker measurement with zero linear error |
| Nonlinearity exercised | All six language/layout combinations at each container changed absolute-gate membership, 23 → 37 retained absolute blocks (12 increases total) |
| Negative and race checks | All 12 refused, including actual late post-read same-stat source mutation and competing destination creation retaining its sentinel |
| Project and originals | No project mutation; all source role/header/payload hashes checked and original recorder sources offline |

Measured before/after results (same for RIFF and RF64; target -23 ±0.55
LUFS, ceiling -1 dBTP; M&E is peak-gated, not programme loudness-targeted):

| Layout | Same gain across M&E/original/dub (dB) | Original in → out (LUFS) | Dub in → out (LUFS) | M&E 4× peak (dBTP) |
|---|---:|---:|---:|---:|
| Stereo | +14.497369093 | -37.868 → -23.370500 | -37.127 → -22.629500 | -23.985049 |
| 5.1(side) | +12.986717630 | -36.367 → -23.380748 | -35.606 → -22.619252 | -5.110779 |
| 7.1 | +12.905329222 | -36.282 → -23.376898 | -35.528 → -22.623102 | -5.192167 |

Both programme LFE channels are exact digital silence, while the M&E
has a deliberate intersample transient; an otherwise acceptable target
with -24 dBTP M&E ceiling was refused. A genuinely louder dubbed
programme was also refused instead of applying per-programme gain.
Reopened output measurement, source SHA rehash, and transactional
publication were demonstrated, not inferred from tool status.

## Reproducibility and retained evidence

The final native candidate was tested by the ordinary
`tests/native_shared_mastering_stdio.py` proof harness with independent
reference and real Linux race checks enabled in
`tools/validation/native_shared_mastering_panel.py`. The complete
independent reference used NumPy 2.3.5, SciPy 1.17.0, libebur128 1.2.6
and FFmpeg 7.1.6. Both actual manifest hashes reproduce the earlier
integrated candidate exactly.

- Evidence directory `w37-shared-mastering-b08da3a87071/` contains both
  actual native master packages, reviewed FLOAT32 native source
  localization and stem reels, retained original offline technical
  wav files, `metrics.json`, and visually reviewed proof PNG.
- RIFF manifest SHA-256
  `207a492dbfa3e92853f031e0f961e2bdbc8de58e5bb8633ebafa4ea3e5fc079e`.
- RF64 manifest SHA-256
  `58fe0ec25ad7f4b8d77c4addf2e21d74d523bec0e85d981c4e6b8a062855d9f6`.
- Metrics SHA-256
  `2240f66ebbd5e4a39ff3b9dbbca1eb4fedfb9f2c220ee8164a27735548acad5d`.
- `native-shared-mastering-proof.png` (1480×1000), SHA-256
  `e544e7a37dba2979a9be755a3506ba22bb70caa39c43bb952d2c460e45995d2d`.

This is evidence of the stated bounded BS.1770-5 measured,
shared-gain PCM24 localization mastering workflow, not product-wide
broadcast certification, a subjective listening test, a limiter,
integer stem additive closure, or proof of all possible format/gain
profiles.

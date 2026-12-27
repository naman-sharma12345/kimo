# Authored stereo and mono compatibility masters

The legacy stereo timeline mixer intentionally runs independently of the
saved native surround graph. Use `export_surround_fold_down` instead to
print the exact authored 5.1 program as a derived stereo or mono PCM24 WAV.
This is a reference compatibility print, not an automatic second artistic
mix, matrix-encoded surround, bass management or binaural rendering.

```json
{
  "path": "compatibility.wav",
  "layout": "stereo",
  "output_gain_db": -6,
  "delivery": {"mode": "verify", "max_true_peak_dbtp": -1}
}
```

The tool requires an authored graph. It prints its same final native PCM24
master privately (including routing, all authored DSP, master limiter,
absolute-time clocks and optional source delivery contract), then applies the
explicit reference matrix to those integer samples. This deliberate
post-quantization derivation makes it a reproducible companion of the
actual native surround deliverable, rather than a mix of a different
intermediate float signal. The source itself must be a valid unclipped master.

The fixed decimal coefficients are from [ITU-R BS.775-3, Table 2](https://www.itu.int/rec/R-REC-BS.775-3-201208-S/en),
with columns in native WAVE speaker order FL, FR, FC, LFE, SL, SR:

| Output | FL | FR | FC | LFE | SL | SR |
|---|---:|---:|---:|---:|---:|---:|
| stereo FL | 1 | 0 | 0.7071 | 0 | 0.7071 | 0 |
| stereo FR | 0 | 1 | 0.7071 | 0 | 0 | 0.7071 |
| mono FC | 0.7071 | 0.7071 | 1 | 0 | 0.5 | 0.5 |

LFE is deliberately excluded: editorial essentials belong in the main
channels. Opposite-phase signals can cancel in the mono compatibility signal.
No automatic loudness/phase manipulation, per-channel gain or limiter is
inserted. The explicit common `output_gain_db` (−96…0, default 0) follows the
matrix. A sum above full scale fails before replacing any existing output.
At unity gain, exact integer coefficient numerators preserve the specified
half-LSB rounding rule. PCM24 is nearest integer (ties away from zero,
positive full scale maps to the largest representable code), without dither.

`source_gain_db` (−96…0) and `source_delivery` are the native master print's
optional trim and [delivery contract](SURROUND_DELIVERY.md). To reproduce an
already specified master, use the same settings for its source. For a
compatibility output, `delivery` independently analyzes or verifies the
**actual emitted** mono or stereo PCM24. It defaults to analyze. Supply a
loudness target/tolerance and/or maximum true peak to verify. There is no
implicit post-fold-down normalization; use explicit output gain and reprint
(or normalize the native source with `source_delivery`). Intersample peaks
are estimated by the same BS.1770-5 reconstruction filter as native delivery.
The meter reports only the actual mono/stereo channels, with unit front
channel loudness weights. The result also records the reference matrix,
recognized output channel order, gain settings, exact sample range and SHA256
of both source and output PCM payloads, excluding headers and pad bytes.

Both files use bounded streaming disk I/O. The derived master preserves the
source's exact integer sample span, including crop timing at rational FPS.
RIFF or RF64 carries an explicit FL/FR or FC speaker mask. Odd mono PCM24
payloads include the required zero chunk pad, outside the data length. Private
headers and file lengths are checked before reading; the final private output
is reopened and independently hashed/metered before atomic publication.
Files may be replaced only with `overwrite:true`. An invalid graph, native
master failure, fold-down overload, failed verification or cancellation
preserves the previous compatibility file. The project/graph is not modified.

Proof: `KIMO_BIN=target/debug/kimo-mcp python3 tests/surround_fold_down_stdio.py`.
The native fixture uses independent six-channel technical signals, exact
integer scalar matrix oracle, actual FFmpeg PCM and EBU measurement, odd
mono lengths, source/derived digests, crop, phase and LFE behavior, and
transactional failed overload/verification. `--oracle-only` checks the
independent WAV/FFmpeg backend fixture alone, without claiming native Kimo
execution.

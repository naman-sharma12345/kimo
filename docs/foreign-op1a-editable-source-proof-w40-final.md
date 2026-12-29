# W40 verified foreign OP1a editable source — final native receipt

Exact native production candidate `4be3f55eb6d4` SHA-256
`b975b2c346661f3f22439c4c19679e248af983324fbf3d4bee8b7bb1445a83ee`.
The proof is a fresh actual BBC BMX 1.6.0 independently authored foreign
MXF, **not** a Kimo private package or round-trip manifest. Source
timecode `10:11:12:03` and project record start 7 were explicitly
different.

| Independent verified result | Actual measurement |
|---|---|
| Source | 4 complete actual 1920×1080/25 frames, two CC0 stock derivatives, technical chart and legal signed-overunity YUV test |
| Format | Physical source one body partition; VC-3 CID1235, legal10-bit co-sited BT.709, signed transfer; standard physical FL/FR PCM24 |
| Native physical code | 16,588,800 complete native 10-bit component words exactly equal to direct FFmpeg MXF decode |
| Input encoder distortion | actual lossy max/RMSE code errors 9/.893137, 12/1.234436, 4/.622475, 0/0; no lossless VC-3 claim |
| Native Float32 renderer | 33,177,600 complete RGBA words exactly equal to independent NumPy math and official OpenEXR full-Float32 read, zero unequal words and max error 0 |
| Signed legal source control | 2,073,600 negative RGB and 2,073,600 over-unity RGB working values retained |
| Native PCM24 source | 15,360 channel words exact in independent SDK/KLV and FFmpeg decode, canonical stereo WAV, actual Kimo source and pre-volume/post-filter PCM |
| Native timeline | A/V group ticks at 48k: 13440 to 21120, exact source in zero. Actual linked head trim: 11,520 PCM words each stage and 8,294,400 complete FLOAT32 raster words equal exact source ordinal 1 |
| Portability | Actual undo/save/reload, full relocation, exact verified plate relink, generic collection/open/replay; 3 immutable media assets, 36,963,671 bytes |
| Adversarial | 21 typed refusals, including same-stat native picture/original-for-audio/mix, inert original, unpin/downgrade, generic native extension, occupied, wrong hash, hostile primer/footer/index/timecode, oversize, symlink/FIFO. All 4 rehashed malformed metadata cases fail for the same structural reason with every external SDK setting absent |
| Conditional schema36 | previous accepted `b90bc78bf009` refuses newer-schema project transactionally; old reader SHA `2ee7032d949546ff9fbb4be9110af6f278f4fba72606a8177e74e815f79e34cf` |

## Real discovered and corrected source consumption race

The intermediate actual native binary `d2b080536565` consumed the
mutable original WAV path after its verification. A controlled equal-size
all-zero transient decoy swapped in by the FFmpeg launch wrapper then
restored original SHA before return produced 7,680/15,360 wrong read
samples, max absolute difference 0.24999702. This was a genuine
admission-to-consumption time-of-check/time-of-use race.

The final candidate decodes only a guarded create-new private exact
snapshot. Four real FFmpeg launches in each final proof used distinct
private `source.wav` paths while the same equal-size decoy occupied the
live WAV, then the original was restored. All 15,360 actual source
samples, all 15,360 post-filter samples, all 15,360 neutral mixed samples
and every one of 3,840 actual demuxed PCM24 channel words of the partial
ProRes MOV remained exact. This proves the consumed source guard without
attaching an incompatible native_pcm certificate or claiming arbitrary
creative master processing preserves source words.

## Durable proof identifiers

- Exact independently authored foreign MXF SHA-256:
  `17a4fce4391f5c1f05b8db10e6c991346d2cc5067622dc46fe95220b897bfe60`.
- Fresh actual directory `w40-native-op1a-4be3f55e/` proof.json:
  `7f8e6784f511926b9e12e05c1c89b2c49aa4b7dc35fb1c363ed473e3a3503563`.
- Actual native stock/technical contact sheet,
  `foreign-op1a-native-panel.png` SHA
  `dfdfb5da9da9302bbea5d47bcfb5ad7c4d6fbaba4e45f904180cd331f6a6acb5`.
  It is presentation-only clipped in display, not the signed working
  float data, which are retained in complete actual EXRs.
- Actual neutral partial delivery `immutable-pcm-range.mov` SHA
  `fbf79e827cb078a73f74651cf81d2b0eaf6dbe9203f221642cb34de1c4c45970`.
- First live-source race receipt
  `w40-audio-race-before/proof.json` SHA
  `c716ab4fa251f80453c203e3b0db78aa84a6385372853141dee00ad5c1c918cc`.
- Independent corrected race against that earlier unchanged source,
  `w40-audio-race-guarded/proof.json` SHA
  `d4194f7fac6da65654419262053e9f785162bbad71f8919186189408b79ef7fd`.
- Previous reader conditional-schema refusal receipt
  `w40-op1a-old-schema-refusal.json` SHA
  `caa138a2e3e2502f9f3076a070ea12c8678ac6de7dd2e939a72d7008763812f3`.

Scope is the explicit admitted producer-independent physical 1080p25
VC-3/PCM24 FL-FR workflow. It is not generic OP1a/DNxHR, scene camera
IDT, arbitrary PCM clocks, DCP or comparative product superiority.

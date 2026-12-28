# W37 final actual cinema picture Track File proof

Production candidate `b08da3a87071`, native binary SHA-256 `6af0832ec9dd74814bdac40ea9397870bdd2b230ba2ff1f08326dd76e757a500`. Final independent proof JSON SHA-256 `fa5b9c1bfb50d154decf902975f2ccec6314833d240f8a78f6b3da3be23cd0e7`. Executed the actual public Kimo MCP commands, not a simulated MXF wrapper or synthetic proof result. This is a qualified, reviewed display-linear 2K/24 picture profile, not a complete DCP or DCI/display-calibration certification.

## Actual native picture outputs

| Profile | Actual MXF bytes | Complete file SHA-256 | Picture edit units |
|---|---:|---|---:|
| Rec.709 D65 | 2,475,079 | `7363bfb220798b8c9ae32d45051704f453d4c3bc7cc7faa45b96deea689871b7` | 3 |
| P3-D65 | 252,508 | `23f41c7f3845449215caad53ccc482f445a94f451c19a37bb76000c4b23bebf4` | 1 |

Official CineCert asdcplib 2.13.2 independent `asdcp-unwrap` reproduced all four complete original compressed J2C codestreams (2,693,735 bytes), matching Kimo's extracted native file bytes exactly. Rust native physical KLV scan validates before the SDK reads foreign MXF, then cross-checks the native actual essence bytes, explicit XYZ12 RGBA/J2K descriptor and primer mappings, exact variable edit-unit index and terminal RIP. Rec.709 physical edit-unit offsets are 16,524, 945,039 and 2,247,120 bytes; P3-D65 uses 16,524. Fresh SDK asset UUIDs change complete MXF hashes between invocations; the three Rec.709 original J2C, pre-quantization raster and reconstructed native XYZ12 hashes remain exactly identical between the first actual and hardened final production candidates.

The photographic source is independently authored intended display-linear 2K derivatives from the reviewed CC0 Mount Hood (Pastelitodepapa) and speedboat (bellergy) stock; no claim of newly captured 2K camera detail or HDR acquisition. Kimo evaluates a real managed -1 stop grade on the first plate. The official OpenEXR SDK 3.5.5 independently read all four complete native 2048×1080 FLOAT32 RGBA record rasters, 141,557,760 bytes, and found zero differing words from independent input/grade expectations. The independent D65 matrix/power oracle matched every precompression code raster SHA. Both distinct decoder implementations independently measured all 26,542,080 reconstructed 12-bit XYZ component words (53,084,160 canonical U16LE bytes per decoder).

| Actual picture | J2C bytes | FFmpeg native decoder RMS / peak codes | Direct OpenJPEG SDK RMS / peak codes | Maximum inter-decoder code difference |
|---|---:|---:|---:|---:|
| Mt. Hood | 928,495 | 0.557587 / 5 | 0.557582 / 5 | 1 |
| Speedboat | 1,302,061 | 1.224411 / 9 | 1.224433 / 9 | 1 |
| Rec.709 numeric chart | 227,566 | 0.293517 / 3 | 0.293593 / 3 | 1 |
| P3-D65 numeric chart | 235,613 | 0.271577 / 3 | 0.271703 / 3 | 1 |

The encoding is intentionally lossy irreversible 9/7 JPEG2000; these are code-domain errors, not linear luminance percentages or a lossless claim. All actual complete per-component and aggregate errors are below the same unchanged 4-code per-component RMS / 64-code peak quality gate, with the actual textured speedboat frame close to the 1,302,083-byte maximum cinema2K codestream budget. At P3 saturated red chart coordinate `(x=550,y=20)`, intended native RGB is `[1,0,0,1]`, the independent physical XYZ12 oracle gives `[3002,2246,0]`, and both independent decoder reconstructions yield exactly `[3002,2246,0]`. No negative numerical chromaticity residue or hidden clipping is required.

## Safety and transactional refusal outcomes

All eighteen actual negative scenarios refused without changed live project or partial final publication: transparent gap, deliberately too-tight decoded quality, conservative work cap, exact original snapshot cap, existing output, unpinned original, same-size/same-time changed original, wrong record clock, out-of-display values, mismatching complete material source hash, newly rehashed forged physical XYZ layout, newly rehashed small MXF with 0xffffffff footer IndexByteCount (explicit native refusal *before SDK*), contradictory rehashed primer mapping, oversized original file, nonregular FIFO leaf, symlink leaf, actual competing directory preserved, and source mutation after immutable private source snapshots already existed during real rendering. The latter mutation was deliberately on the independently authored proof fixture, not the CC0 original video, and complete original fixture SHA-256 was revalidated after restoration. The protected competing directory retained its exact sentinel and no other files. Full pinned original snapshot inventories are 106,168,368 bytes (Rec.709) and 35,389,456 bytes (P3-D65); source paths/temporary raw data are never added to the live project or final Track File.

Actual visually inspected display-only reconstructed XYZ→sRGB panel SHA-256 `6dc9aac1b3e8d4399c032837da604e2a308c58a4db5de27a4ce3496b1fcfc2ab`, from actual native compressed picture data independently unwrapped and decoded; not a fabricated illustration. Complete proof, exact picture-track MXFs, their reviewed extracted native codestreams, photographer provenance and source fixture hashes are retained outside the source tree. Full raw SDK render rasters were checked and their complete code/float hashes retained before removing transient duplicate EXRs.

Independent adapter provenance: CineCert SDK source revision `d53aac87d1e52d71bbc47631911e75e01e6ad328`; actual private picture bridge SHA-256 `6bc3ac834cb97f65743fdbdc2e2e47f715828ef17389340f30f7fa80f7f302fc`; actual configured FFmpeg executable SHA-256 `51ed6e2755d9e0a99607670e0783784be02bde417c933e7fc41ec5693b450983`; direct OpenJPEG SDK reader executable SHA-256 `95e6874cd78bfb78cab966b5c8ff4c4c188f8cff42b91060725f5e08ad0079ae`, built from official v2.5.3 `openjpeg.h` SHA-256 `a4d612777a74fc6986b508a4ed7bafeb69501f1253ff5921ac75621ae014f772` against installed libopenjp2 2.5.3 SHA-256 `aa1654c4757c8b37f744d1b12c75f19166b298c05c0c8dbcff5467e300e3da18`. All reference SDK and native tools are separately configured/credited, no protected source content or third-party executable bundled in Kimo.

Reproduction: see [verified cinema picture Track File](verified-cinema-picture-track.md) and `tools/validation/native_cinema_picture_stock.py`; full final proof used a single retained independently authored fixture group from the earlier actual native run with each complete original fixture SHA reverified.

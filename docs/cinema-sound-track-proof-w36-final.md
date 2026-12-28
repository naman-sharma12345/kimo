# W36 cinema sound Track File: final native candidate proof

Fresh SDK/native/FFmpeg verification passed on native production
candidate `bcc15d1a99e8`, complete binary SHA-256
`d31f9b8914bd79dedf150b5b659f130726c4b8298e2ea311aa2e098a934f8fb5`.

The trusted local bridge was built against unmodified official CineCert
AS-DCP Lib release 2.13.2, commit
`d53aac87d1e52d71bbc47631911e75e01e6ad328`, with complete executable
SHA-256
`93a2c9700d68c92ea236ba5041db11ee8f0dfab441166050bfc777506c9cc8d3`.
See [the local SDK build and license](../tools/asdcp/README.md).

| Verified fact | Actual result |
|---|---|
| Native reviewed source | Real RIFF and RF64 48 kHz PCM24 5.1 reels, independently verified 48/96 kHz technical source words |
| Sound Track File | Plaintext SMPTE OP-Atom MXF, 24 fps, six 2,000-sample indexed edit units each |
| Physical payload | 216,000 exact PCM bytes per file, 432,000 total |
| Actual 5.1 channel assignment | `060e2b340401010b0402021003010100` |
| Exact PCM SHA-256 (both files) | `4e077bd92d83d3e8f69fb47b2060b981bae9193f62f75e76f2340a5a8d39d7b2` |
| Independent checks | All SDK indexed edit-unit words, actual primer/descriptor/partitions/index/RIP/source UMID-asset UUID, Python raw KLV oracle, full FFmpeg decode |
| Negative cases | All 15 refused, including real post-copy source mutation and competing destination creation |
| Ordinary native gate without SDK | All seven expected input/missing-SDK refusals passed; 216,000 independent source bytes verified |

All per-edit-unit PCM hashes and signed first/last physical channel
words match the first integrated candidate exactly. The SDK creates
fresh unique MXF asset and metadata instance UUIDs, so complete
wrap-file/descriptor hashes correctly differ on each new export.

Final candidate actual output identifiers:

- RIFF-derived MXF asset UUID `3831d033b3fd4260a0291eb05c39792f`,
  file SHA-256 `593278e62b90f570ad79fe2520c83fb7ef14036d3d6a25c4205b1373eb9fc9f0`.
- RF64-derived MXF asset UUID `53c503163c354dcdaeeae0d97f374a11`,
  file SHA-256 `8c01daa8979b9b1e5963d905d84ed4307ad0a5853615d20e7e98f9c2fc2d7e4f`.
- Evidence directory `w36-cinema-sound-track-bcc15d1a99e8/` retains
  both actual MXFs, exact independent extracted PCM, reviewed native
  source WAVs, provenance and `metrics.json`
  (SHA-256 `d9cb3af12efa18902798295d156754d088b9da076e6b93f5339f520aadbe7a4b`).
- Visually reviewed `native-cinema-sound-track-proof.png`
  (SHA-256 `015c8e1dd984e30adc22db7d7bc09387924ef1916cdd06ec93832f7a612225c6`).

This proves the stated, bounded unencrypted cinema sound Track File
profile. It is not a complete DCP, product-wide certification, cinema
hardware projection/listening test, or certification of Dolby Atmos,
DCI, loudness or all possible SMPTE profiles.

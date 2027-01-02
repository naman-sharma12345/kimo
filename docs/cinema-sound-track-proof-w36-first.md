# W36 cinema sound Track File: first integrated native proof receipt

**Candidate-specific evidence, not final production acceptance.**

- Native binary checkpoint `858e1b07cb2f`,
  SHA-256 `a27388789886bdd2b640765737d320aba44ab848129c46a0857a98926c0b4f96`.
- Locally source-built optional CineCert SDK bridge:
  official release 2.13.2, source commit
  `d53aac87d1e52d71bbc47631911e75e01e6ad328`;
  bridge SHA-256 `93a2c9700d68c92ea236ba5041db11ee8f0dfab441166050bfc777506c9cc8d3`.
  Unmodified SDK static libraries, GNU C++ 14.2.0 and OpenSSL 3.5.10.
  See [local build and license](../tools/asdcp/README.md).
- Two genuine native RIFF/RF64 reels, each 12,000 samples at 48 kHz with
  six independent named speakers, from original nonmusical 48/96 kHz
  technical source edits. Original edit media offline for wrapping.
- Both actual plaintext SMPTE OP-Atom MXF files contain six indexed
  edit units at 24 fps, exactly 2,000 samples × six channels × three
  bytes = 36,000 PCM bytes per unit.
- **432,000 actual physical PCM payload bytes exact** across both wrap
  cases: independent original-word oracle, SDK indexed reopen, native
  KLV/primer/descriptor/partition/index/RIP/source-asset validation,
  independent Python KLV parsing and full FFmpeg extraction.
  Both source container formats give PCM SHA-256
  `4e077bd92d83d3e8f69fb47b2060b981bae9193f62f75e76f2340a5a8d39d7b2`.
- Actual WaveAudioDescriptor 5.1 Configuration 1 ChannelAssignment UL
  `060e2b340401010b0402021003010100`.
- The first run produced RIFF-derived MXF file SHA-256
  `f7ca4216a4f201d9a14d740db885545f8ff645f0dbe3d8dddff35e4898c67d2a`
  and RF64-derived file SHA-256
  `9d1ea278fe03ad8affcdec2454992649a07acfff8a18ae45ab018351b726ff77`.
  Asset UUIDs are intentionally fresh; full file hashes need not match
  a fresh successful export.
- **15 actual refused cases** including bad executable trust, wrong
  clock/representation/header/digest, truncated/extended source,
  existing output, a live post-copy source mutation, and a competing
  destination whose sentinel remained unchanged. The native session
  remains unchanged. A separate run without SDK configuration checked
  216,000 independently authored source bytes and all seven expected
  input/missing-SDK refusals.

Retained actual MXFs, FFmpeg PCM and provenance in the first candidate
evidence directory `w36-cinema-sound-track-858e1b07cb2f/`:

- `metrics.json`: SHA-256
  `b70672465d80b17228d7b9c7c5d5f71198e9d923a7df531cf41eb8845f5460de`
- `native-cinema-sound-track-proof.png`: SHA-256
  `8407fe04d554e5e23bb40cbeae2f3de43348dd09848742dfe205c805233f5a1e`

This is an actual sound Track File interoperability result, not a full
DCP, projector/audio hardware check, loudness or DCI certification.

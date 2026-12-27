# Native authored surround movie master

`export_surround_movie` joins the production high-bit picture renderer and the actual saved discrete surround graph into one verified movie. It does **not** use the independent legacy stereo mix, an upmix, a lossy AAC/Opus intermediate, or a picture-only success on failed audio.

## Explicit lossless movie profiles

Choose both an output path and the profile:

| `profile` | Path | Picture | Audio |
|---|---|---|---|
| `ffv1_flac_mkv` | `.mkv` | FFV1 native 16-bit integer RGB, configured output signal | 24-bit lossless FLAC, 48 kHz, recognized `5.1(side)` |
| `png_pcm_mov` | `.mov` | lossless PNG RGB48 per frame, configured output signal | 24-bit PCM, 48 kHz, recognized `5.1(side)` |

The FLAC route is intentional: muxing raw PCM24 into Matroska can preserve sample bytes while losing a decoder-recognized speaker declaration. FLAC has no lossy conversion and is independently decoded to verify the exact original PCM24 from the native master. Both profiles fail if the installed encoder, decoder or container cannot carry the specified signal and recognized speaker layout. There is no fallback to untagged six-channel sound or a lower bit depth. PNG-in-MOV video is a large lossless intermediate, not a claim of compatibility with every proprietary editor/player. Both profiles are **opaque, integer display masters**, not floating-point scene-radiance, alpha, deep EXR, or arbitrary HDR mastering-metadata interchange. Explicit static mastering metadata is rejected (the existing supported HEVC route is separate). Picture rendering is the established opaque canvas; the lossless picture encoder refuses a nonopaque output alpha rather than silently discarding it.

Example:

```json
{"path":"feature-master.mov","profile":"png_pcm_mov","start_frame":120,"end_frame":480,"overwrite":false}
```

Author `surround_mix` first. Omitting frame bounds prints the full timeline. Frame bounds are exact integer `[start_frame,end_frame)` on the project clock. The selected PCM span is **the same** `frame_span` used by `export_surround_master`, so crops do not reset bus processors, automation, limiter or spatial motion. One frame-aligned crop can round its own audio span differently from a separately rounded duration; each endpoint is evaluated on the original program sample axis, then both muxed streams start at zero. `output_gain_db`, `delivery` and explicit `allow_unrouted` retain precisely the discrete-master semantics. The returned `audio_master` report preserves actual routing, omitted tracks (if permitted), delivery loudness/true-peak measurements, and native-rate conformance facts. Old `export`, high-bit export and legacy stereo workflows are unchanged.

## Verification before publication

1. Stage the normal authored discrete WAVE/RF64 PCM24 master and native lossless picture in a private same-volume directory. Use the established high-bit color/output transform at absolute timeline frames, without evaluating the independent stereo mix.
2. Mux complete streams without `-shortest`, time-stretch, rate reinterpretation, audio downmix or picture recompression. MOV copies PCM24; MKV encodes integer FLAC24 losslessly. Explicitly verify exactly one picture and one audio stream, expected dimensions/rates/pixel format/codecs/color tags, 48 kHz/24 bits/six channels and recognized `5.1(side)` layout (`FL FR FC LFE SL SR`).
3. Decode/inspect every output frame’s actual PTS, audio frame’s actual PTS and audio sample count. Missing PTS is refused; no decoder “best effort” timestamp inference substitutes for it. MOV is exact on its declared rational frame clock and 1/48000 audio timebase. Matroska's timestamps are nearest container ticks (no more than half a millisecond in these profiles), with the decoded PCM sample lattice separately exact. Both streams start at zero. Check every audio frame's cumulative sample position and reject gaps, duplication, shortened media, unexpected rate or wrong frame count. Timestamp verification text is bounded at 16 MiB per stream and constrained by the session's memory limit; excessively large traces fail closed rather than dropping verification.
4. Hash the actual emitted PCM data from its exact RIFF/RF64 header and payload with the native streaming SHA256 implementation. Compare with a fresh decoder's canonical signed 24-bit little-endian output from the muxed movie. Independently hash the staged picture's compressed packet payload versus the muxed picture. Byte/digest and clock discrepancies refuse publication. No decoder or mux success alone counts as verification.
5. Atomically publish only the complete verified candidate. By default refuse to replace an existing file; `overwrite:true` still preserves prior bytes on any rejected preflight, render, mux or verification. Output needs temporary disk for the picture, native master/DSP spools, and candidate movie. No separate decoded raw audio copy is allocated: verification streams a bounded hash from the native WAVE and the FFmpeg decoder; only bounded timestamp rows and hash data remain in memory. Actual media must remain immutable throughout the operation as in other exports.

The committed actual stdio fixture constructs distinct native speaker impulses and RGB16 picture colors at 30000/1001 fps. It compares both profiles' full/cropped decoded video to the existing high-bit pipeline and their decoded PCM24 to a separate authored-master print **and** independent integer speaker/sample/gain oracle. It verifies exact source/crop origin and terminal sample boundaries, declared color/channel tags, previous-master refusal and wrong-profile refusal. On POSIX it also injects a failed decoded sample-clock probe after the actual movie mux, confirming an already valid prior movie remains byte-for-byte unchanged; the portable clock and transactional tests run on Windows as well. This is a deterministic native supported-profile proof, not an industry-wide performance or compatibility claim.

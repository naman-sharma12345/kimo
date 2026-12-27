# Discrete 5.1 PCM delivery

Use `export_surround_master` for an **authored six-channel audio file**, not a synthetic upmix of the final stereo mix. Existing project files and `export_audio_as` are unchanged. This is an offline audio delivery path, not a six-channel device monitor or a movie muxer.

Example MCP arguments:

```json
{
  "path": "mix-master.wav",
  "start_frame": 0,
  "end_frame": 240,
  "output_gain_db": -3,
  "routes": [
    {"track_id":"track1", "source":"native_5_1"},
    {"track_id":"track2", "source":"stereo_mix", "map":["SL","SR"]},
    {"track_id":"track3", "source":"stereo_mix", "pan":{"x":0,"y":1,"center":1,"lfe":0}}
  ]
}
```

- **Native route:** Reads the first audio stream of each audible media clip, without downmixing. It must explicitly declare 5.1 or 5.1(side), 48 kHz, and PCM signed little-endian (16/24/32-bit), float32 little-endian or FLAC. 5.1 back surrounds are assigned to the two side surround outputs. Delayed first audio and interior timestamp holes are aligned to container time, filling silence instead of sliding later samples early. Unknown layouts/rates, time bases coarser than a sample (or not an integer multiple of the sample clock), and incomplete source spans are rejected. Timeline placement, source in-points, cuts, split-edit audio offsets, per-clip volume/duck envelopes and fades, and track gain are honored. Native clips must be at unity speed and not require pan, remaps or stereo processors. Print any unsupported processing to discrete stems first.
- **Stereo route:** Isolates the selected track and renders it with the existing stereo mixer, including its gain, pan, clip effects and track inserts, before any master processing. Route its two output channels independently or use the panner. A native 5.1 source on this route is deliberately mixed to stereo first.
- **Routing:** Destination speaker names are `FL, FR, FC, LFE, SL, SR`. List one per input channel; null drops that source channel. Multiple sources sent to one speaker sum. With no `map` or `pan`, native tracks retain their six speakers and stereo tracks go to FL/FR. The FilmCraft equal-power panner accepts x (left to right), y (rear to front), center share and LFE gain. A stereo route sends no LFE by default; native LFE passes through by default. An opted-in stereo LFE send is full-band signal, **not** a bass-management crossover.
- **Audibility:** Track mute/solo and clip mute are respected. Explicitly route every unmuted media track (including a track containing video) or use `allow_unrouted:true` for a stem delivery. Missing routes are listed. Program-wide stereo speech leveling must be printed first. One-shot routes sum raw sources and refuse clipping; authored [surround graphs](SURROUND_GRAPH.md) can add buses, sends, sample automation, FIRs and a single shared limiter. For an audible nested composition use a `stereo_mix` route; embedded child and parent gain/clock feed the stereo stem. A `native_5_1` route requires a printed native multichannel stem and rejects the stereo nest. Silent plates and muted nested tracks are allowed. Unreadable nested media is rejected rather than guessed silent.
- **Timing:** Start/end are inclusive/exclusive project-frame indices, defaulting to the whole picture interval. Endpoints independently use the 48 kHz project sample clock. An entire interval of silence still has exactly that many sample frames.
- **Output:** 24-bit integer, 48 kHz interleaved WAVEFORMATEXTENSIBLE with channel mask 0x60F. The header switches to RF64 above the RIFF size limit. Mixing uses float32; final quantization rounds to nearest, with no added dither or automatic normalization. Sample overload fails rather than silently clipping; reduce `output_gain_db` (−96…0). Reported peaks are sample peaks, not oversampled true-peak or loudness compliance readings. An existing file requires `overwrite:true`; failed renders leave the previous master in place. Without overwrite, publication is atomic create-if-absent: a file created even during rendering wins; filesystems lacking hard links safely refuse this mode.
- **Resources:** A new scratch directory lives beside the destination; budget 24 bytes per requested sample frame for the bus, another 24 per frame of the longest overlapping native clip for decoding, and 18 per output frame. Stereo stems retain the existing memory-limited reference mix. Long early-source offsets may require decoding the lead-in; no lossy input seeks.

Run the end-to-end proof with FFmpeg and ffprobe on PATH:
`KIMO_BIN=target/debug/kimo-mcp python3 tests/surround_master_stdio.py`.
It compares every decoded 24-bit sample for native channels, permutations and panning, and checks range timing, a routed stereo strip, rejection without replacing an old master, the existing stereo output, a positive final L-cut tail, and delayed/gapped container streams. Large-file RF64 lengths are unit-tested at the header boundary; this is not an hour-scale I/O benchmark.

Optional [surround delivery targets](SURROUND_DELIVERY.md) provide measured post-quantization programme loudness, per-speaker true-peak estimates and strict verification/normalization without a hidden stereo downmix.

For a derived stereo or mono companion of the authored native master, see
[explicit compatibility fold-down](SURROUND_FOLD_DOWN.md). It does not use the
independent legacy stereo mixer.

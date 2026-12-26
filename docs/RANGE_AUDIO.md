# Audio on selected export ranges

Normal SDR `export`, `export_variants` and `join_export` use the same 48 kHz
stereo timeline clock. A direct export and a join of contiguous, frame-aligned
chunks map both endpoints through the same sample-clock rule. This fixes a
one-sample disagreement at some fractional frame rates (for example, frame 65
at 30000/1001 fps). Explicit subframe starts and joins of differently rated
parts keep their previous seconds-based timing. The source seek policy, audio
lead/tail, keyframes, fades, pan, mix order, limiter ceiling and AAC settings
are unchanged. `audio:false` still bypasses the audio path.

For a bounded shot, a simple mix only needs to start just before the earliest
possibly audible clip, rather than at timeline zero. The mixer keeps the original
clip-local sample index, including split-edit offsets. It includes the master
limiter's 5 ms lookahead before the first onset and after the selection; the
limiter processes intervening history continuously instead of guessing a
preroll. QA compares raw stereo floats with the same slice of a complete mix.

This is **not** constant-memory streaming of a dense feature score. Ordinary
clips are decoded with their original seek and resampling settings. Long clips,
complex effects, retiming/reverse, mixer strips and program-level speech leveling
may require a whole reference mix. If the required buffers exceed the available
budget, the export fails clearly rather than omitting audio, resetting processing,
or changing its timing. `export_high_bit` and `export_audio` retain their separate
existing implementation.

To verify a late cue from an actual saved two-hour timeline against a compact
control under a 360 MiB Kimo heap budget:

```sh
python tests/sparse_audio_range_proof.py /path/to/kimo-mcp /tmp/kimo-audio-proof
```

The test renders only the last twelve picture frames, decodes both AAC streams
to stereo PCM, checks their hashes match and records Linux process-tree RSS.
A normal SDR export or join publishes its destination only after success. If a
late audio pass fails, previous masters remain intact and new target paths remain
absent. If the muxer explicitly recovers a complete video-only intermediate,
the error identifies its separate recovery directory. Held pictures or silent
camera clips are excluded from an otherwise over-budget range plan only after
FFprobe confirms no audio stream. Failed probes never qualify as silent.

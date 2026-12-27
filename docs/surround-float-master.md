# Unclipped floating-point surround programme masters

`export_surround_float_master` prints a saved 48 kHz surround graph to a **new** WAV or RF64 file, with six IEEE float32 channels in FL, FR, FC, LFE, SL, SR order. This is the programme **after** authored submixes, sends, master inserts, master fader, and any explicitly authored linked limiter. It is not an isolated bus tap or an integer master converted back to float.

Finite sample magnitudes above one are preserved. This is useful for turnover and gain staging, but is not permission to play an over-range mix directly into an integer playback chain. Use `export_surround_master` for an actual PCM24 delivery and verify that delivery separately. Existing PCM/stem export behavior is unchanged.

Use `path` plus optional `start_frame`, exclusive `end_frame`, `allow_unrouted`, or `output_gain_db` (common pre-limiter trim, -96 to 0 dB). A stateful limiter or insert processes the continuous programme before the selected crop is emitted. Optional `timeline_origin_samples` adds a 48 kHz BWF time-of-day origin to the first exported timeline sample. Passing a decimal string is supported.

Reopening the output verifies its header, length and hashed sample bytes. Actual float32 values drive loudness/true-peak measurements and six per-speaker over-unity counts. A `delivery` contract can **analyze** or **verify** the measured values. This command does not normalize. Failed validation or target checks leave the destination uncreated; existing files are never overwritten.

Run `KIMO_BIN=/path/to/kimo-mcp python3 tests/surround_float_master_stdio.py` for the independent PCM and FFmpeg checks. The proof uses original technical signals.

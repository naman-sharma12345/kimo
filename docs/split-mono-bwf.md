# Joining a split-mono 5.1 recording

Use `join_split_mono_bwf` to turn six separately delivered, synchronous mono WAV files into a single six-channel BWF. It copies the PCM24 words unchanged. It does not mix, upmix, resample, infer roles from filenames, guess offsets, or change the project.

Supply a new `.wav` output path and a `sources` object with exactly the keys `FL`, `FR`, `FC`, `LFE`, `SL`, `SR`. Each value must contain `path` and the lowercase full-file `sha256` of that reviewed source (including its headers, not just the audio). Relative source paths resolve against the project. No existing output will be replaced.

* Sources must all be actual 48 kHz mono PCM24 RIFF/WAVE or RF64, with a BWF v0, v1, or v2 time reference, the same number of samples, and identical first-sample references. A WAVEFORMATEXTENSIBLE mono speaker mask, if set, must match its assigned speaker. Confirm these are from the same take: a time-of-day field alone does not establish a recording date or common clock calibration.
* Optionally set `start_sample` (zero-based) and `sample_frames`. Both are exact 48 kHz sample counts, not timeline frames. Use decimal strings for large values on clients with restricted integer handling. Omit the count to copy the remainder. The new first-sample time reference is the source reference plus `start_sample`.
* Output is WAVEFORMATEXTENSIBLE 5.1(side) PCM24, mask `0x60f`, with a new BWF header. RIFF automatically promotes to RF64 when required. Ancillary source metadata, including iXML, source identifiers, loudness and coding history, is **not** transferred. This is a new derived interleave, not an archival copy of six recorder headers.
* Input is bounded to one programme day of samples per channel, 1,024 chunks and 16 MiB of ancillary/header data per file. Standard ancillary INFO, JUNK, PAD, iXML, axml and MD5 chunks may be present; unsupported chunks, playlists and RF64 size tables are refused. The crop must start before midnight on the declared time-of-day clock.

The result includes speaker order, exact sample counts, BWF time reference and the SHA256 of the actual interleaved PCM24 bytes. Staging and verification are local to the destination volume; failure leaves no new output. A second-pass per-channel digest checks the exact bytes used, even when source metadata and mtime are unchanged.

Run the independent byte-order, timing, source-pin and refusal proof via
`KIMO_BIN=/path/to/kimo-mcp python3 tests/split_mono_bwf_stdio.py` with FFmpeg and FFprobe on the path. The proof uses original technical PCM fixtures, not a listening-quality comparison.

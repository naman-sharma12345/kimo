#!/usr/bin/env python3
"""Run a real MCP save/reopen + last-12-frames extraction from a 2h edit.

Usage: python3 tests/feature_length_range_proof.py PATH/TO/kimo-mcp [evidence_dir]
Requires ffmpeg and ffprobe. This is a random-access regression, not a claim that
the full 2 hours were rendered. RGB classification tolerates platform encoder rounding.
"""
import argparse
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", nargs="?", type=Path)
    opts = parser.parse_args()
    out = (opts.output or Path(tempfile.mkdtemp(prefix="kimo-long-range-"))).resolve()
    out.mkdir(parents=True, exist_ok=True)
    project, movie = out / "reel.kimo", out / "last-12.mp4"
    fps, seconds = 24, 7200
    start = seconds - 12 / fps
    with Kimo(str(opts.binary.resolve()), timeout=120) as kimo:
        call = kimo.call
        call("new_project", width=160, height=90, fps=fps)
        track = call("add_track")["track_id"]
        for when, duration, color in [
            (0, start, [0, 0, 0]),
            (start, 6 / fps, [1, 0, 0]),
            (start + 6 / fps, 6 / fps, [0, 0, 1]),
        ]:
            call("add_clip", track_id=track, source_type="solid", start=when,
                 duration=duration, color=color)
        call("save_project", path=str(project))
        call("load_project", path=str(project))
        t0 = time.perf_counter()
        result = call("export_variants", start=start, end=seconds, audio=False,
                      low_memory=True, variants=[{"name": "tail", "path": str(movie)}])
        elapsed = time.perf_counter() - t0
        if not result["ok"]:
            raise RuntimeError(result)
        # Peak resident memory of the MCP process on Linux; FFmpeg subprocesses excluded.
        status = Path(f"/proc/{kimo.p.pid}/status")
        hwm = next((int(s.split()[1]) for s in status.read_text().splitlines()
                    if s.startswith("VmHWM:")), None) if status.is_file() else None
    probe = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-show_entries",
        "stream=codec_name,codec_type,width,height,avg_frame_rate,nb_read_frames",
        "-of", "json", str(movie),
    ]))["streams"]
    if (len(probe) != 1 or probe[0]["codec_name"] != "h264"
            or probe[0]["avg_frame_rate"] != "24/1" or probe[0]["nb_read_frames"] != "12"):
        raise AssertionError(probe)
    # Decode actual pixels, not only container metadata. Each frame is solid,
    # so a single area-averaged RGB triplet identifies its authored marker.
    raw = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-i", str(movie), "-an",
        "-vf", "scale=1:1:flags=area", "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
    ])
    markers = [tuple(raw[n:n + 3]) for n in range(0, len(raw), 3)]
    for i, channels in enumerate(markers):
        dominant = 0 if i < 6 else 2
        if channels[dominant] < 160 or any(c > 65 for j, c in enumerate(channels) if j != dominant):
            raise AssertionError((i, markers))
    if len(markers) != 12:
        raise AssertionError(markers)
    evidence = dict(timeline_duration_s=seconds, export_start_s=start,
                    export_seconds=12 / fps, decoded_frames=len(markers),
                    rgb_frame_markers=markers, streams=probe,
                    export_wall_seconds=round(elapsed, 3), mcp_peak_kib=hwm)
    (out / "evidence.json").write_text(json.dumps(evidence, indent=2) + "\n")
    print(json.dumps(evidence))


if __name__ == "__main__":
    main()

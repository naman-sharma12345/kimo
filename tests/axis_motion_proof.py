#!/usr/bin/env python3
"""A/B the axis-aligned area filter through real Kimo MCP and FFmpeg.

One executable runs the exact same layered project in two modes so the build
profile, input pixels, encoder settings and resource policy cannot skew the
comparison. Requires ffmpeg, ffprobe and Python's standard library.

Example: python3 tests/axis_motion_proof.py /path/to/kimo-mcp --width 1920 --frames 4
Use --width 3840 --frames 2 and a suitable --budget-mib for a UHD smoke.
The test checks decoded output equality, not just elapsed time or containers.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo


def write_plate(path, layer):
    """Generate non-flat RGB (including hidden RGB under alpha-zero pixels)."""
    w, h = 320, 180
    header = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)

    def chunk(name, payload):
        return struct.pack(">I", len(payload)) + name + payload + struct.pack(
            ">I", zlib.crc32(name + payload) & 0xFFFFFFFF)

    rows = bytearray()
    for y in range(h):
        rows.append(0)
        for x in range(w):
            alpha = (255 if layer == 0 else
                     max(0, min(255, (y - 24 * layer - (x % 31)) * 9)))
            rows.extend(((x + 3 * y + layer * 60) % 256,
                         (5 * x + y + layer * 42) % 256,
                         (x + y + layer * 87) % 256, alpha))
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def peak_mib(pid):
    try:
        status = Path(f"/proc/{pid}/status").read_text()
    except OSError:
        return None
    for line in status.splitlines():
        if line.startswith("VmHWM:"):
            return int(line.split()[1]) / 1024
    return None


def check_stream(path, width, height, frames):
    streams = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-show_entries",
        "stream=codec_type,width,height,nb_read_frames", "-of", "json", str(path)
    ]))["streams"]
    expected = [{"codec_type": "video", "width": width, "height": height,
                 "nb_read_frames": str(frames)}]
    if streams != expected:
        raise AssertionError((streams, expected))
    raw = subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-map", "0:v",
        "-f", "framehash", "-"
    ]).decode()
    hashes = [line.split(",")[-1].strip() for line in raw.splitlines()
              if not line.startswith("#")]
    assert len(hashes) == frames, hashes
    return hashes


def run(args, work):
    w, h = args.width, args.width * 9 // 16
    env = {"KIMO_OBSERVE": "off", "KIMO_INLINE_IMAGES": "0",
           "KIMO_SPECTATOR": "off", "KIMO_AUTO_PROXY": "off",
           "KIMO_MEM_MB": str(args.budget_mib), "KIMO_THREADS": str(args.threads),
           "KIMO_STAGES": "1"}
    exe = str(args.binary.resolve())
    scene = work / "axis.kimo"
    with patch.dict(os.environ, env), Kimo(exe) as k:
        k.call("project_set", width=w, height=h, fps=24)
        for i, scale in enumerate([1.03, 0.90, 1.10]):
            plate = work / f"plate-{i}.png"
            write_plate(plate, i)
            asset = k.call("import_media", path=str(plate))["asset_id"]
            track = k.call("add_track")["track_id"]
            clip = k.call("add_clip", track_id=track, source_type="media",
                          asset_id=asset, duration=1, start=0)["clip_id"]
            for field, points in [
                ("x", [-6.5 * (i+1) * w / 1920, 6.5 * (i+1) * w / 1920]),
                ("y", [-1.1 * h / 1080, 1.1 * h / 1080]),
                ("scale", [scale, scale + 0.015]),
            ]:
                for t, value in zip([0., 1.], points):
                    k.call("set_keyframe", clip_id=clip, property=field,
                           time=t, value=value, ease="linear")
            k.call("set_motion_blur", clip_id=clip, shutter_angle=180)
        # A genuinely rotating layer is deliberately outside this eligibility
        # gate. Both renders still evaluate the generic rotation/area shader.
        t = k.call("add_track")["track_id"]
        c = k.call("add_shape", track_id=t, shape="rect", width=96 * w / 1920,
                   height=46 * h / 1080, fill=[0.25, 0.78, 0.87],
                   stroke_width=1, duration=1, start=0)["clip_id"]
        k.call("set_keyframe", clip_id=c, property="rotation", time=0., value=17.)
        k.call("set_keyframe", clip_id=c, property="rotation", time=1., value=37.)
        k.call("set_motion_blur", clip_id=c, shutter_angle=180)
        k.call("save_project", path=str(scene))
    results, all_hashes = {}, {}
    for mode in ["off", "on"]:
        out = work / (mode + ".mp4")
        with patch.dict(os.environ, {**env, "KIMO_AXIS_AREA": mode}), Kimo(exe) as k:
            k.call("load_project", path=str(scene))
            start = time.monotonic()
            k.call("export", path=str(out), audio=False, low_memory=True,
                   start=0, end=args.frames/24, crf=17)
            elapsed = time.monotonic() - start
            peak = peak_mib(k.p.pid)
        hashes = check_stream(out, w, h, args.frames)
        all_hashes[mode] = hashes
        results[mode] = {"seconds": elapsed, "mcp_peak_rss_mib": peak,
                         "decoded_hash": hashlib.sha256("".join(hashes).encode()).hexdigest()}
    assert all_hashes["on"] == all_hashes["off"], "decoded frames changed under optimization"
    print(json.dumps({"resolution": [w, h], "frames": args.frames,
                      "threads": args.threads, "budget_mib": args.budget_mib,
                      "all_frames_bitwise_equal": True, **results}, indent=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("--width", type=int, choices=[960, 1920, 3840], default=1920)
    p.add_argument("--frames", type=int, choices=range(1, 25), default=4)
    p.add_argument("--threads", type=int, default=2)
    p.add_argument("--budget-mib", type=int, default=3072)
    p.add_argument("--output", type=Path)
    opts = p.parse_args()
    if opts.output:
        opts.output.mkdir(parents=True, exist_ok=True)
        run(opts, opts.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="kimo-axis-proof-") as d:
            run(opts, Path(d).resolve())

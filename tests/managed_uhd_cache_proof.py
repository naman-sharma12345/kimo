#!/usr/bin/env python3
"""Actual MCP regression: active UHD float decode working set and low-budget refusal.

python3 tests/managed_uhd_cache_proof.py PATH/TO/kimo-mcp [--baseline PATH/TO/main-mcp]
No external media: three PNG fixture cases come from axis_motion_proof.py.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch

from axis_motion_proof import peak_mib, write_plate
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo, KimoError


def frame_info(path, width):
    stream = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height", "-of", "json", str(path)
    ]))["streams"][0]
    assert (stream["width"], stream["height"]) == (width, width * 9 // 16)
    frame = subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-map", "0:v", "-f", "framehash", "-"
    ]).decode()
    return next(line.split(",")[-1].strip() for line in frame.splitlines()
                if not line.startswith("#"))


def run(exe, work, width, mib, same_asset=False, want_export=False):
    work.mkdir(parents=True, exist_ok=True)
    ffmpeg = shutil.which("ffmpeg")
    trace = work / "decode-count"
    trace.write_text("")
    env = {"KIMO_MEM_MB": str(mib), "KIMO_THREADS": "1", "KIMO_OBSERVE": "off",
           "KIMO_INLINE_IMAGES": "0", "KIMO_SPECTATOR": "off", "KIMO_AUTO_PROXY": "off"}
    if os.name == "posix":
        shim = work / "ffmpeg"
        shim.write_text("#!" + sys.executable + "\n"
                        "import os,sys\n"
                        "if 'rawvideo' in sys.argv and '-vf' in sys.argv and any(a.endswith(('plate-0.png','plate-1.png')) for a in sys.argv):\n"
                        "    with open(os.environ['KIMO_UHD_TRACE'],'a') as f:f.write('decode\\n')\n"
                        "os.execv(os.environ['KIMO_UHD_FFMPEG'],[os.environ['KIMO_UHD_FFMPEG'],*sys.argv[1:]])\n")
        shim.chmod(0o755)
        env.update(PATH=str(work)+os.pathsep+os.environ["PATH"],
                   KIMO_UHD_TRACE=str(trace), KIMO_UHD_FFMPEG=ffmpeg)
    with patch.dict(os.environ, env), Kimo(str(exe.resolve()), timeout=180) as k:
        c = k.call
        c("project_set", width=width, height=width*9//16, fps=24)
        c("set_color_pipeline", settings={"enabled": True, "working_gamut": 0,
          "input_gamut": 0, "input_transfer": 1, "output_gamut": 0, "output_transfer": 1})
        assets = []
        for i in range(1 if same_asset else 2):
            source = work / f"plate-{i}.png"
            write_plate(source, i)
            assets.append(c("import_media", path=str(source))["asset_id"])
        for i in range(2):
            t = c("add_track")["track_id"]
            clip = c("add_clip", track_id=t, source_type="media",
                     asset_id=assets[0 if same_asset else i],
                     start=(i / 24 if same_asset else 0), duration=0.5)["clip_id"]
            if i:
                c("set_property", clip_id=clip, property="opacity", value=0.67)
        trace.write_text("")
        started = time.monotonic()
        try:
            image = work / "output.png"
            c("render_frame", time=0.125, path=str(image))
            result = {"ok": True, "decoded_png_hash": frame_info(image, width)}
            if want_export:
                picture = work / "output.mp4"
                response = c("export", path=str(picture), audio=False, low_memory=True,
                             start=0.125, end=0.125+1/24, crf=18)
                assert abs(response["duration"] - 1/24) < 1e-6
                result["one_frame_export_hash"] = frame_info(picture, width)
        except KimoError as e:
            result = {"ok": False, "error": e.text}
            # Still responsive after rejection: this must not be a subprocess
            # abort or leave the caller with a dead MCP connection.
            assert k.tools()
        report = dict(engine=k.server_info, width=width, budget_mib=mib,
                      elapsed_seconds=time.monotonic()-started,
                      peak_mcp_rss_mib=peak_mib(k.p.pid), **result)
        if os.name == "posix":
            report["source_decodes"] = len(trace.read_text().splitlines())
        return report


def proof(args, work):
    results = {}
    results["uhd_two_layers"] = run(args.binary, work/"uhd", 3840, 4096,
                                    want_export=args.export)
    assert results["uhd_two_layers"]["ok"], results
    results["offset_shared_still"] = run(args.binary, work/"shared", 3840, 1024,
                                         same_asset=True)
    assert results["offset_shared_still"]["ok"], results
    if os.name == "posix":
        assert results["offset_shared_still"]["source_decodes"] == 1, results
    results["low_budget"] = run(args.binary, work/"low", 3840, 512)
    assert not results["low_budget"]["ok"], results
    assert "budget" in results["low_budget"]["error"] or "cache" in results["low_budget"]["error"], results
    results["hd_control"] = run(args.binary, work/"hd", 1920, 4096)
    assert results["hd_control"]["ok"], results
    if args.baseline:
        results["baseline_hd"] = run(args.baseline, work/"baseline-hd", 1920, 4096)
        assert results["baseline_hd"]["ok"], results
        assert results["baseline_hd"]["decoded_png_hash"] == results["hd_control"]["decoded_png_hash"], results
        results["baseline_uhd"] = run(args.baseline, work/"baseline-uhd", 3840, 4096)
        assert not results["baseline_uhd"]["ok"], results
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("--baseline", type=Path)
    p.add_argument("--export", action="store_true", help="also encode a real UHD frame")
    args = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="kimo-uhd-cache-") as tmp:
        proof(args, Path(tmp))

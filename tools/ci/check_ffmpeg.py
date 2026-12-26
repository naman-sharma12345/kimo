#!/usr/bin/env python3
"""Early fail-closed integration prerequisite check, with actual encoded media."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def run(args):
    p = subprocess.run(args, check=False, capture_output=True, text=True, timeout=60)
    if p.returncode:
        raise RuntimeError(f"{' '.join(map(str, args))} exited {p.returncode}: {p.stderr.strip()}")
    return p.stdout


def stream(probe, path):
    data = json.loads(run([probe, "-v", "error", "-select_streams", "v:0",
        "-count_frames", "-show_entries",
        "stream=codec_name,pix_fmt,color_space,color_range,color_transfer,color_primaries,nb_read_frames",
        "-of", "json", str(path)]))
    return data["streams"][0]


def check(probe, path, expected):
    actual = stream(probe, path)
    for key, want in expected.items():
        if actual.get(key) != want:
            raise RuntimeError(f"{path.name}: expected {key}={want!r}, got {actual.get(key)!r}")
    print(path.name, json.dumps(actual, sort_keys=True))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ffmpeg", default="ffmpeg")
    ap.add_argument("--ffprobe", default="ffprobe")
    args = ap.parse_args()
    try:
        print(run([args.ffmpeg, "-version"]).splitlines()[0])
        print(run([args.ffprobe, "-version"]).splitlines()[0])
        with tempfile.TemporaryDirectory(prefix="kimo-ffmpeg-check-") as name:
            root = Path(name)
            def encode(filename, options, frames=3, size="64x48"):
                path = root / filename
                run([args.ffmpeg, "-hide_banner", "-v", "error", "-nostdin",
                    "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=24",
                    "-frames:v", str(frames), "-fps_mode", "passthrough",
                    "-threads", "1", *options, str(path)])
                return path
            h264 = encode("h264.mp4", ["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            check(args.ffprobe, h264, {"codec_name": "h264", "pix_fmt": "yuv420p", "nb_read_frames": "3"})
            hevc = encode("hlg.mp4", ["-c:v", "libx265", "-pix_fmt", "yuv420p10le",
                "-x265-params", "pools=none:frame-threads=1:log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc:range=limited",
                "-tag:v", "hvc1", "-color_primaries", "bt2020",
                "-color_trc", "arib-std-b67", "-colorspace", "bt2020nc", "-color_range", "tv"])
            check(args.ffprobe, hevc, {"codec_name": "hevc", "pix_fmt": "yuv420p10le",
                "color_primaries": "bt2020", "color_transfer": "arib-std-b67",
                "color_space": "bt2020nc", "color_range": "tv", "nb_read_frames": "3"})
            ffv1 = encode("highbit.mkv", ["-c:v", "ffv1", "-level", "3", "-pix_fmt", "gbrp16le"], 1)
            check(args.ffprobe, ffv1, {"codec_name": "ffv1", "pix_fmt": "gbrp16le", "nb_read_frames": "1"})
            # Use the same runtime priority and real constant-quality encoder
            # options as Kimo's AV1 preset; validate a decoded AV1 elementary
            # stream on both Linux and Windows rather than checking a banner.
            encoders=run([args.ffmpeg,"-hide_banner","-encoders"])
            names={f[1] for line in encoders.splitlines() if len(f:=line.split())>=2 and len(f[0])==6 and f[0].startswith("V")}
            if "libsvtav1" in names:
                opts=["-c:v","libsvtav1","-preset","8","-crf","30"]
            elif "libaom-av1" in names:
                opts=["-c:v","libaom-av1","-cpu-used","6","-row-mt","1","-b:v","0","-crf","30"]
            else:
                raise RuntimeError("FFmpeg lacks both supported AV1 software encoders (libsvtav1/libaom-av1)")
            av1=encode("av1.mp4",opts+["-pix_fmt","yuv420p","-movflags","+faststart"],size="128x96")
            check(args.ffprobe,av1,{"codec_name":"av1","pix_fmt":"yuv420p","nb_read_frames":"3"})
            for p in (h264, hevc, ffv1,av1):
                run([args.ffmpeg, "-v", "error", "-nostdin", "-i", str(p), "-f", "null", "-"])
        print("FFmpeg integration prerequisites passed.")
        return 0
    except (OSError, RuntimeError, ValueError, KeyError, IndexError, subprocess.TimeoutExpired) as exc:
        print(f"FFmpeg integration prerequisites FAILED: {exc}")
        print("Install an FFmpeg 6.1+ build with libx264, libx265, FFV1, libsvtav1 or libaom-av1, and ffprobe, then retry.")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

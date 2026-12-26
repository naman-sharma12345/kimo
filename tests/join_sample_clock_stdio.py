"""Native command-only J/L/rate edit test with NTSC and one continuous AAC track.
All input sources generated locally as non-musical technical test clocks.
Requires ffmpeg/ffprobe. Run tests/join_sample_clock_stdio.py BINARY OUTPUT_DIR.
"""
import argparse
import array
import hashlib
import json
import os
from pathlib import Path
import random
import subprocess
import sys
import wave

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("binary", type=Path)
p.add_argument("output", type=Path)
args = p.parse_args()
out = args.output.resolve()
out.mkdir(parents=True, exist_ok=True)
os.environ["KIMO_INLINE_IMAGES"] = "0"
os.environ["KIMO_OBSERVE"] = "off"
ff = ["ffmpeg", "-nostdin", "-v", "error", "-threads", "2", "-y"]
# Deterministic dual-channel technical noise at 44.1 kHz with occasional
# peaks. Independent of Kimo's edit clocks and PCM resampler.
sr = 44100
rng = random.Random(813)
pcm = array.array("h")
for i in range(sr * 7):
    scale = 2 if i < sr // 2 else 1
    pcm.extend([rng.randint(-13000, 13000) * scale, rng.randint(-13000, 13000) * scale])
if sys.byteorder != "little":
    pcm.byteswap()
with wave.open(str(out / "technical.wav"), "wb") as wav:
    wav.setparams((2, 2, sr, len(pcm) // 2, "NONE", "not compressed"))
    wav.writeframes(pcm.tobytes())
src = out / "clock-source.mkv"
# Compact optical slate records every original source picture frame. This
# can be read after H.264 export despite different GOPs across chunk joins.
marks = ["drawbox=x=18:y=75:w=132:h=12:c=black:t=fill"]
for bit in range(8):
    marks.append(f"drawbox=x={21+15*bit}:y=77:w=10:h=8:c=white:t=fill:enable='mod(floor(n/{2**bit}),2)'")
subprocess.run(
    ff + ["-f", "lavfi", "-i", "testsrc2=s=160x90:r=30000/1001:d=7",
          "-i", str(out / "technical.wav"), "-vf", ",".join(marks),
          "-c:v", "libx264", "-crf", "16", "-pix_fmt", "yuv420p",
          "-c:a", "pcm_s16le", "-shortest", str(src)],
    check=True,
)
fps = 30000 / 1001
def sec(frame):
    return frame / fps

def audio(path):
    return subprocess.check_output(ff + ["-i", str(path), "-map", "0:a:0",
        "-f", "s16le", "-ar", "48000", "-ac", "2", "pipe:1"])

def source_ids(path):
    raw = subprocess.check_output(ff + ["-i", str(path), "-map", "0:v:0",
        "-vf", "crop=128:8:20:78,format=gray", "-f", "rawvideo", "pipe:1"])
    size = 128 * 8
    assert len(raw) % size == 0
    return [sum((raw[i+3*128+5+bit*15] > 128) << bit for bit in range(8))
            for i in range(0, len(raw), size)]

def info(path):
    return json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-count_frames",
        "-show_entries", "stream=codec_type,nb_read_frames,r_frame_rate,duration_ts,duration,start_time",
        "-of", "json", str(path)]))["streams"]

results = {}
for variable_speed in [False, True]:
    name = "rate" if variable_speed else "ordinary"
    with Kimo(exe=str(args.binary.resolve()), timeout=120) as k:
        c = k.call
        c("new_project", width=160, height=90, fps=fps)
        tr = c("add_track")["track_id"]
        asset = c("import_media", path=str(src))["asset_id"]
        ids = []
        shots = [(0.35, 1.), (2.00, 1.25 if variable_speed else 1.),
                 (4.30, 0.8 if variable_speed else 1.)]
        for i, (in_point, speed) in enumerate(shots):
            ids.append(c("add_clip", track_id=tr, source_type="media", asset_id=asset,
                start=sec(i*30), duration=sec(30), in_point=in_point, speed=speed)["clip_id"])
        c("set_split_edit", clip_id=ids[1], kind="j", seconds=.119)
        c("set_split_edit", clip_id=ids[2], kind="l", seconds=.081)
        c("set_audio", clip_id=ids[0], volume=1.5, fade_in=.09)
        c("set_audio", clip_id=ids[1], volume=1.1)
        c("set_audio", clip_id=ids[2], volume=.7, fade_out=.05)
        c("save_project", path=str(out / (name+".kimo")))
        full = out / (name+"-single.mp4")
        c("export", path=str(full), start=sec(1), end=sec(65), audio=True,
          low_memory=True, crf=15)
        parts = []
        for i, (first, end) in enumerate([(1, 23), (23, 51), (51, 65)]):
            part = out / (name+f"-part{i}.mp4")
            c("export", path=str(part), start=sec(first), end=sec(end),
              audio=False, low_memory=True, crf=15)
            parts.append(str(part))
        joined = out / (name+"-join.mp4")
        c("join_export", parts=parts, path=str(joined), start=sec(1))
    original_frames, joined_frames = source_ids(full), source_ids(joined)
    assert len(original_frames) == len(joined_frames) == 64
    assert len(set(original_frames)) > 20, "source optical witness is invalid"
    assert original_frames == joined_frames, (name, original_frames, joined_frames)
    pcm1, pcm2 = audio(full), audio(joined)
    assert pcm1 and len(pcm1) == len(pcm2)
    assert pcm1 == pcm2, f"{name}: continuous AAC PCM changed (possibly one-sample tail drift)"
    results[name] = {
        "joined_frames": len(joined_frames),
        "source_frame_ids_exact": True,
        "stereo_decoded_aac_frames": len(pcm1)//4,
        "decoded_pcm_sha256": hashlib.sha256(pcm1).hexdigest(),
        "exact_decoded_pcm": True,
        "single_streams": info(full), "joined_streams": info(joined),
    }
print(json.dumps(results, indent=2))
(out / "receipt.json").write_text(json.dumps(results, indent=2)+"\n")

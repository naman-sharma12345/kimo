"""Frame-identity proof for original-time dialogue cuts, through actual MCP and H.264.
Run: python tests/silence_edit_stdio.py /path/to/kimo-mcp OUTPUT_DIRECTORY
Optional --plate: an original 640x360/24fps, 8s silent source to mark instead of testsrc2.
The tiny binary edge slate encodes each source frame's identity for independent checking.
"""
import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("binary")
parser.add_argument("output", type=Path)
parser.add_argument("--plate", type=Path)
args = parser.parse_args()
output = args.output.resolve()
output.mkdir(parents=True, exist_ok=True)
source = output / "timecoded-source.mp4"
movie = output / "dialogue-edit.mp4"
env_ffmpeg = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y"]
feed = ["-i", str(args.plate)] if args.plate else ["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24:duration=8"]
# Drawbox enable is evaluated per frame. The band remains legible after a codec round-trip.
mark = ["drawbox=x=500:y=337:w=130:h=15:c=black:t=fill"]
for bit in range(8):
    mark.append(f"drawbox=x={503+bit*15}:y=340:w=10:h=8:c=white:t=fill:enable='mod(floor(n/{2**bit}),2)'")
subprocess.run(env_ffmpeg + feed + ["-vf", ",".join(mark), "-frames:v","192", "-an", "-c:v","libx264","-pix_fmt","yuv420p","-crf","14",str(source)], check=True)
os.environ["KIMO_INLINE_IMAGES"] = "0"
ranges = [[1, 2.5], [2, 3], [1, 2.5], [5.5, 6]]
with Kimo(exe=str(Path(args.binary).resolve())) as k:
    c = k.call
    c("project_set", width=640, height=360, fps=24)
    track = c("add_track", name="DIALOGUE PICTURE")["track_id"]
    asset = c("import_media", path=str(source))["asset_id"]
    c("add_clip", track_id=track, source_type="media", asset_id=asset, duration=8, start=0)
    initial = c("get_project")
    plan = c("remove_silence_cuts", track_id=track, ranges=ranges, dry_run=True)
    assert c("get_project") == initial, "preview mutated the project"
    assert plan["ranges"] == [[1,3],[5.5,6]], plan
    edit = c("remove_silence_cuts", track_id=track, ranges=ranges)
    assert edit["ranges"] == plan["ranges"] and edit["removed_seconds"] == 2.5, edit
    result = c("get_project")
    c("undo")
    assert c("get_project") == initial
    c("redo")
    assert c("get_project") == result
    c("save_project", path=str(output/"dialogue-edit.kimo"))
    c("load_project", path=str(output/"dialogue-edit.kimo"))
    c("render_frame", time=2, path=str(output/"dialogue-edit.png"), inline="never")
    c("export", path=str(movie), audio=False, crf=16)
raw = subprocess.check_output(env_ffmpeg + ["-i",str(movie),"-map","0:v:0","-vf","crop=128:8:502:340,format=gray","-f","rawvideo","pipe:1"])
frame_bytes = 128*8
assert len(raw)%frame_bytes == 0
ids = [sum((raw[i + 4*128 + 5 + bit*15] > 128) << bit for bit in range(8)) for i in range(0,len(raw),frame_bytes)]
expected = list(range(24)) + list(range(72,132)) + list(range(144,192))
assert ids == expected, {"decoded_frames":len(ids),"expected":len(expected),"first_mismatches":[(i,a,b) for i,(a,b) in enumerate(zip(ids,expected)) if a != b][:8]}
print(json.dumps({"decoded_frames":len(ids),"expected_frames":len(expected),"every_source_frame_matched":True,"canonical_ranges":edit["ranges"],"removed_seconds":edit["removed_seconds"],"splices":edit["splice_times"],"picture_only":True,"undo_redo":True,"project_reopened":True},indent=2))

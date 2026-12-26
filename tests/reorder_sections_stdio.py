"""Native MCP verification of a section permutation, including H.264 source-frame
identity and lossless PCM (not merely timeline metadata). Requires ffmpeg; PCM oracle uses only the Python standard library."""
import argparse
import array
import json
import os
import random
from pathlib import Path
import subprocess
import sys
import wave

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo
p = argparse.ArgumentParser(description=__doc__)
p.add_argument("binary")
p.add_argument("output", type=Path)
args = p.parse_args()
out = args.output.resolve()
out.mkdir(parents=True, exist_ok=True)
os.environ["KIMO_INLINE_IMAGES"] = "0"
os.environ["KIMO_OBSERVE"] = "off"
ff = ["ffmpeg", "-nostdin", "-loglevel", "error", "-y"]
# Same source identity independent of encoder timing, coded visibly into the frame.
picture = out / "clock.mp4"
marks = ["drawbox=x=500:y=337:w=130:h=15:c=black:t=fill"]
for bit in range(8):
    marks.append(f"drawbox=x={503+bit*15}:y=340:w=10:h=8:c=white:t=fill:enable='mod(floor(n/{2**bit}),2)'")
subprocess.run(ff+["-f","lavfi","-i","testsrc2=size=640x360:rate=24:duration=8","-vf",",".join(marks),"-an","-c:v","libx264","-pix_fmt","yuv420p","-crf","15",str(picture)],check=True)
# Independent audio source: seeded technical noise, not a soundtrack/music.
sound = out / "clock.wav"
sr = 48000
rng = random.Random(134)
with wave.open(str(sound),"wb") as wav:
    pcm = array.array("h", (rng.randrange(-5000, 5000) for _ in range(sr * 8 * 2)))
    if sys.byteorder != "little":
        pcm.byteswap()
    wav.setparams((2,2,sr,len(pcm)//2,"NONE","not compressed"))
    wav.writeframes(pcm.tobytes())
order = [[96,144],[0,48],[144,192],[48,96]]
with Kimo(exe=str(Path(args.binary).resolve())) as k:
    c = k.call
    c("project_set",width=640,height=360,fps=24)
    video = c("add_track",name="PICTURE")["track_id"]
    audio = c("add_track",name="AUDIO")["track_id"]
    for path,track,tool in [(picture,video,"add_clip"),(sound,audio,"add_audio_clip")]:
        asset = c("import_media",path=str(path))["asset_id"]
        options={} if tool=="add_audio_clip" else {"source_type":"media"}
        c(tool,track_id=track,asset_id=asset,start=0,duration=8,**options)
    for i in range(4):
        c("add_marker",name=f"SHOT-{i}",time=i*2,duration=2)
    c("export_audio_as",path=str(out/"before.wav"),overwrite=True)
    original=c("get_project")
    history=c("history_list")
    plan=c("reorder_timeline_sections",ranges=order,dry_run=True)
    assert c("get_project")==original and c("history_list")==history
    result=c("reorder_timeline_sections",ranges=order,expect_revision=plan["revision"])
    assert result["new_clip_pieces"]==6 and result["duration_frames"]==192,result
    after=c("get_project")
    marker_source=[int(m["name"].split("-")[1]) for m in sorted(after["markers"],key=lambda m:m["time"])]
    assert marker_source==[2,0,3,1], marker_source
    assert len(c("history_list")["undo"])==len(history["undo"])+1
    c("undo");assert c("get_project")==original
    c("redo");assert c("get_project")==after
    c("save_project",path=str(out/"reordered.kimo"))
    c("load_project",path=str(out/"reordered.kimo"))
    c("export",path=str(out/"after.mp4"),audio=False,crf=16)
    c("export_audio_as",path=str(out/"after.wav"),overwrite=True)
raw=subprocess.check_output(ff+["-i",str(out/"after.mp4"),"-map","0:v:0","-vf","crop=128:8:502:340,format=gray","-f","rawvideo","pipe:1"])
size=128*8
ids=[sum((raw[i+4*128+5+bit*15]>128)<<bit for bit in range(8)) for i in range(0,len(raw),size)]
expected=[i for a,b in order for i in range(a,b)]
assert ids==expected,{"actual":ids[:20],"expected":expected[:20],"count":len(ids)}
def samples(path):
    decoded=subprocess.check_output(ff+["-i",str(path),"-f","s32le","-ac","2","-ar",str(sr),"pipe:1"])
    result = array.array("i")
    assert result.itemsize == 4, "32-bit PCM needs 32-bit signed integer storage"
    result.frombytes(decoded)
    if sys.byteorder != "little":
        result.byteswap()
    return result
before=samples(out/"before.wav")
after=samples(out/"after.wav")
expected_audio=array.array("i")
for a,b in order:
    expected_audio.extend(before[2*(a*sr//24):2*(b*sr//24)])
assert len(after) == len(expected_audio) == 8*sr*2, (len(after),len(expected_audio))
max_error = 0
wrong_samples = 0
for observed, expected in zip(after, expected_audio):
    delta = abs(observed - expected)
    max_error = max(max_error, delta)
    wrong_samples += delta > 512
# 24-bit mixer quantization allowance = two 24-bit LSBs (512 in decoded S32).
assert max_error <= 512, {"max_pcm_error_32bit":max_error,"wrong_samples":wrong_samples}
print(json.dumps({"project_frames_verified":len(ids),"pcm_frames_verified":len(after)//2,"channels":2,
    "max_pcm_error_24bit_lsb":float(max_error/256),"every_marker_moved":True,"one_undo_redo":True,
    "ranges":result["sections"],"native_save_reload":True},indent=2))

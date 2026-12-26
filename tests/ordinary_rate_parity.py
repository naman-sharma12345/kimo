"""Check unchanged normal-forward picture mode across old and new Kimo binaries.
Use real PCM-bearing video source made by picture_audio_conform_stdio.py.
Requires repository/examples on PYTHONPATH. No external media; audio fixture is deterministic samples.
"""
import argparse,hashlib,json,os,subprocess
from pathlib import Path
from mcp_client import Kimo
p=argparse.ArgumentParser()
p.add_argument("baseline",type=Path)
p.add_argument("candidate",type=Path)
p.add_argument("fixture",type=Path)
p.add_argument("output",type=Path)
a=p.parse_args()
out=a.output.resolve();out.mkdir(exist_ok=True,parents=True)
os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";os.environ["KIMO_MEM_MB"]="360"
def digest(path):
    pcm=subprocess.check_output(["ffmpeg","-nostdin","-v","error","-i",str(path),"-map","0:a:0","-f","s32le","-ac","2","-ar","48000","pipe:1"])
    assert len(pcm)==12000*8 and any(pcm),(path,len(pcm))
    return hashlib.sha256(pcm).hexdigest()
def run(binary,label):
    result={}
    with Kimo(exe=str(binary.resolve()),timeout=90)as k:
        c=k.call;c("new_project",width=160,height=90,fps=24)
        track=c("add_track")["track_id"];aid=c("import_media",path=str(a.fixture.resolve()))["asset_id"]
        cid=c("add_clip",track_id=track,asset_id=aid,source_type="media",start=0,duration=.25,in_point=.25)["clip_id"]
        c("set_audio",clip_id=cid,volume=.85,fade_in=.02,fade_out=.03,fade_curve="smooth")
        c("set_audio_pan_key",clip_id=cid,time=0.,value=-.3)
        c("set_audio_pan_key",clip_id=cid,time=.25,value=.4)
        c("set_audio_volume_key",clip_id=cid,time=0.,value=.85)
        c("set_audio_volume_key",clip_id=cid,time=.25,value=.65)
        for rate,explicit_reverse in [(1.,False),(.5,False),(1.5,False),(1.,True)]:
            c("set_speed",clip_id=cid,speed=rate)
            c("set_audio",clip_id=cid,reverse=explicit_reverse)
            key=f"{rate}-audio_reverse-{explicit_reverse}"
            for tool in ["export_audio","export_audio_as"]:
                path=out/f"{label}-{key}-{tool}.wav"
                args={"overwrite":True} if tool=="export_audio_as" else {}
                c(tool,path=str(path),**args)
                result[f"{key}/{tool}"]=digest(path)
    return result
old=run(a.baseline,"baseline");new=run(a.candidate,"candidate")
assert old==new,{k:(old[k],new[k]) for k in old if old[k]!=new[k]}
print(json.dumps({"stereo_frames_each":12000,"bit_identical_pairs":len(old),"old_new_digests":old},indent=2))

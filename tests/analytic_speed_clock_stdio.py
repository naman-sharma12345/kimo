"""Native synthetic FFV1 picture ids + stereo PCM source clock, no external media."""
import argparse,array,hashlib,json,math,os,subprocess,sys,wave
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"examples"))
from mcp_client import Kimo,KimoError
p=argparse.ArgumentParser();p.add_argument("binary",type=Path);p.add_argument("output",type=Path);p.add_argument("--old",type=Path)
a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=True)
os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";os.environ["KIMO_MEM_MB"]="360"
ff=["ffmpeg","-nostdin","-v","error","-y"];sr=48000
def source(i):return i%2048-1024,i*3%4000-2000
def integral(t):return .25*min(t,.3125)+.75*max(0,min(t,.75)-.3125)+.5*max(0,t-1.)
def rate(t):return .25 if t<.3125 else .75 if t<.75 else 0. if t<1 else .5
wav=out/"source.wav";media=out/"source.mkv";raw=array.array("h",[v for i in range(sr*2) for v in source(i)])
if sys.byteorder!="little":raw.byteswap()
with wave.open(str(wav),"wb")as w:w.setparams((2,2,sr,len(raw)//2,"NONE","not compressed"));w.writeframes(raw.tobytes())
subprocess.run(ff+["-f","lavfi","-i","nullsrc=s=32x16:r=24:d=2,format=rgb24,geq=r='4*N':g='3*N+5':b='200-3*N'","-i",str(wav),"-c:v","ffv1","-pix_fmt","bgr0","-c:a","pcm_s16le","-shortest",str(media)],check=True)
def pcm(path):
    vals=array.array("i",subprocess.check_output(ff+["-i",str(path),"-map","0:a:0","-f","s32le","-ac","2","-ar","48000","pipe:1"]))
    if sys.byteorder!="little":vals.byteswap()
    return vals
results={}
with Kimo(exe=str(a.binary.resolve()),timeout=120)as k:
 c=k.call;c("new_project",width=32,height=16,fps=24);c("project_set",render_quality="legacy")
 tr=c("add_track")["track_id"];aid=c("import_media",path=str(media))["asset_id"]
 clip=c("add_clip",track_id=tr,asset_id=aid,source_type="media",start=0,duration=1.25,in_point=.25)["clip_id"]
 times=[0.,.25,.5,.75,.875,1.125]
 def picture(t,name):
  f=out/(name+".png");c("render_frame",time=t,path=str(f))
  b=subprocess.check_output(ff+["-i",str(f),"-f","rawvideo","-pix_fmt","rgb24","pipe:1"])
  return hashlib.sha256(b).hexdigest()
 refs={str(t):picture(math.floor(integral(t)*24+1e-6)/24,"ref-"+str(t)) for t in times}
 c("set_speed_ramp",clip_id=clip,clock="analytic_v2",ease="hold",keys=[[0,.25],[.3125,.75],[.75,0],[1,.5]])
 assert refs=={str(t):picture(t,"analytic-"+str(t)) for t in times}
 full=out/"full.wav";c("export_audio_as",path=str(full),overwrite=True);got=pcm(full)
 expected=[]
 for i in range(60000):
  t=i/sr;pos=12000+integral(t)*sr;j=math.floor(pos);u=pos-j
  expected.extend(round(65536*(x*(1-u)+y*u)) if rate(t)>0 else 0 for x,y in zip(source(j),source(j+1)))
 assert len(got)==len(expected)==120000
 err=max(abs(x-y)for x,y in zip(got,expected));assert err<=256,err
 results.update(max_24bit_lsb_error=err/256,stereo_frames=len(got)//2,picture_ids=len(refs))
 saved=out/"analytic-v2.kimo";c("save_project",path=str(saved))
 assert json.loads(saved.read_text())["kimo"]["schema_version"]==3
 c("load_project",path=str(saved))
 assert refs=={str(t):picture(t,"reload-"+str(t)) for t in times}
 c("split_clip",clip_id=clip,at=.5)
 assert refs=={str(t):picture(t,"split-"+str(t)) for t in times}
 split=out/"split.wav";c("export_audio_as",path=str(split),overwrite=True)
 splitpcm=pcm(split);assert len(splitpcm)==len(got);e=max(abs(x-y)for x,y in zip(got,splitpcm));assert e<=256,e
 results["split_max_24bit_lsb_error"]=e/256
 # A fresh explicit fast visual V2 ramp can exist, but its audible output
 # must refuse before any prior requested master is replaced.
 c("load_project",path=str(saved));c("set_speed_ramp",clip_id=clip,clock="analytic_v2",ease="linear",keys=[[0,1.5]])
 prior=out/"prior.mp4";prior.write_bytes(b"prior master")
 try:c("export",path=str(prior))
 except KimoError as x:assert "0..1x" in str(x),str(x)
 else:raise AssertionError("unexpected audible faster v2 export")
 assert prior.read_bytes()==b"prior master"
 results["unsupported_audio_refused_preserving_master"]=True
# Native camera source cadence differs from project cadence (10->24).
# Correct conformed source phase is unchanged by a one-project-frame split.
mismatch=out/"source-10fps.mkv"
subprocess.run(ff+["-f","lavfi","-i","nullsrc=s=32x16:r=10:d=2,format=rgb24,geq=r='10+10*N':g='5*N+5':b='200-4*N'","-c:v","ffv1","-pix_fmt","bgr0",str(mismatch)],check=True)
with Kimo(exe=str(a.binary.resolve()),timeout=120)as k:
 c=k.call;c("new_project",width=32,height=16,fps=24);c("project_set",render_quality="legacy")
 tr=c("add_track")["track_id"];aid=c("import_media",path=str(mismatch))["asset_id"]
 clip=c("add_clip",track_id=tr,asset_id=aid,source_type="media",start=0,duration=.5)["clip_id"]
 c("set_speed_ramp",clip_id=clip,clock="analytic_v2",keys=[[0,1]])
 def marked(when,prefix):
  f=out/(prefix+str(when)+".png");c("render_frame",time=when,path=str(f))
  return hashlib.sha256(subprocess.check_output(ff+["-i",str(f),"-f","rawvideo","-pix_fmt","rgb24","pipe:1"])).hexdigest()
 before=[marked(i/24,"10fps-before-") for i in range(12)]
 c("split_clip",clip_id=clip,at=1./24.)
 assert before==[marked(i/24,"10fps-after-") for i in range(12)]
 results["source_10fps_to_24fps_split_picture_identical"]=len(before)
 c("undo");c("set_time_mode",clip_id=clip,mode="reverse")
 assert before[::-1]==[marked(i/24,"10fps-reverse-") for i in range(12)]
 c("split_clip",clip_id=clip,at=.25)
 assert before[::-1]==[marked(i/24,"10fps-reverse-split-") for i in range(12)]
 results["half_open_reverse_and_split_picture_identical"]=len(before)
if a.old:
 with Kimo(exe=str(a.old.resolve()),timeout=60)as k:
  try:k.call("load_project",path=str(saved))
  except KimoError as e:assert "schema_version 3 is newer" in str(e),str(e)
  else:raise AssertionError("old binary silently adopted unsupported clock")
 results["old_loader_refused_v3"]=True
print(json.dumps(results,indent=2))

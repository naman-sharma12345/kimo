"""Native MCP reverse/freeze witness from exact PCM and real video. No music."""
import argparse,array,json,os,subprocess,sys,wave,hashlib
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"examples"))
from mcp_client import Kimo,KimoError
p=argparse.ArgumentParser();p.add_argument("binary",type=Path);p.add_argument("output",type=Path)
a=p.parse_args();out=a.output.resolve();out.mkdir(exist_ok=True,parents=True)
os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";os.environ["KIMO_MEM_MB"]="360"
src=out/"clock.wav";sr=48000
def srcval(i):return [i%2048-1024,i*3%4000-2000]
raw=array.array("h",[v for i in range(sr*3)for v in srcval(i)])
if sys.byteorder!="little":raw.byteswap()
with wave.open(str(src),"wb")as w:
 w.setparams((2,2,sr,len(raw)//2,"NONE","not compressed"));w.writeframes(raw.tobytes())
ff=["ffmpeg","-nostdin","-v","error","-y"]
video=out/"clock.mkv"
subprocess.run(ff+["-f","lavfi","-i","testsrc2=s=160x90:r=24:d=3","-i",str(src),"-c:v","libx264","-pix_fmt","yuv420p","-c:a","pcm_s16le","-shortest",str(video)],check=True)
def pcm(path,codec="s32le"):
 return subprocess.check_output(ff+["-i",str(path),"-map","0:a:0","-f",codec,"-ac","2","-ar","48000","pipe:1"])
def expected_source(speed):
 for i in range(6000):
  x=12000+(5999-i)*speed;n=int(x);u=x-n
  for q,r in zip(srcval(n),srcval(n+1)):yield round((q*(1-u)+r*u)*65536)
results={}
with Kimo(exe=str(a.binary.resolve()),timeout=90)as k:
 c=k.call;c("new_project",width=160,height=90,fps=24)
 t=c("add_track")["track_id"];aid=c("import_media",path=str(video))["asset_id"]
 clip=c("add_clip",track_id=t,asset_id=aid,source_type="media",start=0,duration=.125,in_point=.25)["clip_id"]
 c("set_time_mode",clip_id=clip,mode="reverse")
 for speed in [1.,1.5,.5]:
  c("set_speed",clip_id=clip,speed=speed);f=out/f"reverse-{speed}.wav";c("export_audio_as",path=str(f),overwrite=True)
  got=array.array("i",pcm(f))
  if sys.byteorder!="little":got.byteswap()
  expect=list(expected_source(speed));assert len(got)==len(expect)==12000
  maximum=max(abs(x-y)for x,y in zip(got,expect));assert maximum<=256,(speed,maximum)
  results[str(speed)]={"stereo_frames":len(got)//2,"max_24bit_lsb_error":maximum/256}
  c("set_audio",clip_id=clip,reverse=True);g=out/f"reverse-explicit-{speed}.wav";c("export_audio_as",path=str(g),overwrite=True);assert pcm(g)==pcm(f)
  c("set_audio",clip_id=clip,reverse=False)
 c("set_time_mode",clip_id=clip,mode="freeze",at=.05)
 hold=out/"held.wav";c("export_audio_as",path=str(hold),overwrite=True);assert not any(pcm(hold))
 results["freeze_silent"]=True
 # Unsupported audible reverse must never replace an old WAV, preview, or
 # custom-format master with silently missing audio. These are tiny files.
 c("set_time_mode",clip_id=clip,mode="reverse")
 c("set_audio",clip_id=clip,highpass=100)
 sentinel=b"prior output must remain untouched"
 for tool,ext,kw in [
     ("export_audio",".wav",{}),
     ("export_audio_as",".wav",{"overwrite":True}),
     ("preview_range",".mp4",{"audio":True}),
     ("export_format",".webm",{"format":"webm_opus","overwrite":True}),
 ]:
  dest=out/("refused-"+tool+ext);dest.write_bytes(sentinel)
  try:c(tool,path=str(dest),**kw)
  except KimoError as e:assert "picture-linked reverse" in str(e),(tool,str(e))
  else:raise AssertionError(tool+" silently accepted unsupported audio")
  assert dest.read_bytes()==sentinel,tool
 try:c("loudness_report")
 except KimoError as e:assert "picture-linked reverse" in str(e),str(e)
 else:raise AssertionError("loudness silently accepted unsupported audio")
 results["unsupported_routes_preserve_previous"]=True
# Audio starts 0.5 seconds after the camera clock. Reverse a source slice
# covering 0.4..0.65s: 7200 samples of reversed audio followed by 4800 silence.
delayed=out/"delayed.mkv"
subprocess.run(ff+["-f","lavfi","-i","testsrc2=s=160x90:r=24:d=3","-itsoffset","0.5","-i",str(src),
                   "-map","0:v:0","-map","1:a:0","-c:v","libx264","-pix_fmt","yuv420p","-c:a","pcm_s16le","-t","3",str(delayed)],check=True)
with Kimo(exe=str(a.binary.resolve()),timeout=90)as k:
 c=k.call;c("new_project",width=160,height=90,fps=24)
 t=c("add_track")["track_id"];aid=c("import_media",path=str(delayed))["asset_id"]
 i=c("add_clip",track_id=t,asset_id=aid,source_type="media",start=0,duration=.25,in_point=.4)["clip_id"]
 c("set_time_mode",clip_id=i,mode="reverse");dest=out/"delayed-reverse.wav";c("export_audio_as",path=str(dest),overwrite=True)
 got=array.array("i",pcm(dest))
 if sys.byteorder!="little":got.byteswap()
 exp=[q*65536 for i in range(12000) for q in (srcval(7199-i) if i<7200 else (0,0))]
 assert len(got)==len(exp)==24000
 err=max(abs(x-y)for x,y in zip(got,exp));assert err<=256,err
 results["delayed_reverse"]= {"max_24bit_lsb_error":err/256,"audible_frames":7200,"silent_frames":4800}
# A short real reversed camera clip at the end of a two-hour timeline
# must not require full-film PCM allocation. Compare the exact AAC payload
# decoded against a short control at the same relative clip boundaries.
digests={}
for end in [2.,7200.]:
 with Kimo(exe=str(a.binary.resolve()),timeout=120)as k:
  c=k.call;c("new_project",width=160,height=90,fps=24);t=c("add_track")["track_id"]
  c("add_clip",track_id=t,source_type="solid",color=[.1,.2,.3],start=0,duration=end-.75)
  aid=c("import_media",path=str(video))["asset_id"]
  i=c("add_clip",track_id=t,asset_id=aid,source_type="media",start=end-.75,duration=.75,in_point=.25,speed=1.5)["clip_id"]
  c("set_time_mode",clip_id=i,mode="reverse")
  f=out/f"late-{end}.mp4";c("export",path=str(f),start=end-.5,end=end,audio=True,low_memory=True)
  digests[str(end)]=hashlib.sha256(pcm(f,"s16le")).hexdigest()
assert len(set(digests.values()))==1,digests
results["sparse_reverse_aac_sha256"]=digests
print(json.dumps(results,indent=2))

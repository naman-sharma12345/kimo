#!/usr/bin/env python3
"""Actual native J/L edit witness from previously verified two CC0 CFR reels.

Usage: python linked_sound_roll_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
STOCK-DIR contains original mthood.webm and speedboat.webm; the source
ordinal-preserving excerpts are regenerated with the sister proof module.
No soundtrack is fetched. The two microphone pairs are original test PCM.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import wave

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw
from linked_source_patch_stock import checked_original, prep_video

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from mcp_client import Kimo, KimoError

W, H = 320, 180
FPS = 30000/1001
SR = 48000


def samp(f):
    return (2*f*1001*SR + 30000)//60000


def t(f):
    return f*1001/30000


def hashfile(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def nt_reel(p, dest):
    # Explicitly reinterpret the selected native source *ordinals* on the
    # NTSC editing lattice. No assertion that original speedboat was CFR.
    rgb = subprocess.check_output(["ffmpeg", "-nostdin", "-v", "error", "-i", str(p),
        "-map", "0:v:0", "-an", "-pix_fmt", "rgb24", "-threads:v", "1", "-f", "rawvideo", "pipe:1"])
    assert len(rgb)==32*W*H*3
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pixel_format","rgb24",
        "-video_size",f"{W}x{H}","-framerate","30000/1001","-i","pipe:0","-an","-c:v","png",
        "-threads:v","1","-video_track_timescale","30000",str(dest)],input=rgb,check=True)
    q=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=time_base:frame=best_effort_timestamp","-of","json",str(dest)]))
    assert q["streams"][0]["time_base"]=="1/30000"
    assert [int(x["best_effort_timestamp"]) for x in q["frames"]]==[1001*i for i in range(32)]


def generate(p, seed):
    i=np.arange(SR,dtype=np.int64)[:,None]
    ch=np.arange(2,dtype=np.int64)[None,:]
    v=((73*i+233*ch+149*seed)%4093-2046).astype("<i2")
    with wave.open(str(p),"wb") as w:
        w.setparams((2,2,SR,len(v),"NONE","not compressed"))
        w.writeframes(v.tobytes())
    return v


def render(c,out,label):
    frames=[]
    for f in range(1,12):
        path=out/f"{label}-{f:03}.exr"
        c("render_float_exr",time=t(f),path=str(path))
        with OpenEXR.File(str(path),separate_channels=True) as fd:
            a=np.stack([fd.channels()[k].pixels for k in "RGBA"],axis=-1)
        assert a.shape==(H,W,4) and a.dtype==np.float32 and np.isfinite(a).all()
        frames.append(a)
    return frames


def sound(c,out,label,cut,raw):
    wav=out/f"{label}.wav"
    c("export_audio",path=str(wav))
    with wave.open(str(wav),"rb") as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    lo,hi=samp(1),samp(12)
    assert len(got)>=hi
    exp=np.zeros(got.shape,dtype=np.int32)
    exp[lo:cut]=raw[0][501:501+cut-lo].astype("i4")+raw[1][1801:1801+cut-lo]
    k=cut-samp(6)
    exp[cut:hi]=raw[2][3001+k:3001+k+hi-cut].astype("i4")+raw[3][4001+k:4001+k+hi-cut]
    exp=(exp.astype(np.float32)/32768*32767).astype("<i2")
    assert np.array_equal(got,exp),(label,np.flatnonzero(got!=exp)[:10])
    return int(got.size)


def snapshot(c,out,name):
    p=out/f"{name}.kimo";c("save_project",path=str(p))
    return json.loads(p.read_text())


def same(a,b):
    assert len(a)==len(b)
    for x,y in zip(a,b):
        assert x.tobytes()==y.tobytes()


def panel(out,before,rows):
    canvas=Image.new("RGB",(1000,650),"#102138");d=ImageDraw.Draw(canvas)
    d.text((20,15),"KIMO  |  Sample-exact dual-system sound cuts",fill="white",font_size=28)
    d.text((20,54),"Fixed picture, independently verified audio. Real CC0 camera excerpts.",fill="#bfe2ee",font_size=17)
    def draw(a,x):
        v=np.clip(a[:,:,:3],0,1);q=np.where(v<=.0031308,12.92*v,1.055*np.power(v,1/2.4)-.055)
        canvas.paste(Image.fromarray(np.uint8(np.round(np.clip(q,0,1)*255))),(x,90))
    draw(before[5],20);draw(before[6],344)
    d.text((24,279),"Last unchanged picture before cut",fill="white",font_size=14)
    d.text((347,279),"First unchanged picture after cut",fill="white",font_size=14)
    x0,x1=200,950
    center=samp(7)
    def x(q):return round(x0+(q-(center-180))/(360)*(x1-x0))
    for row,(label,cut) in enumerate(rows):
        y=333+row*83
        d.text((20,y),label,fill="white",font_size=18)
        d.rectangle((x0,y,x(cut),y+26),fill="#207b95")
        d.rectangle((x(cut),y,x1,y+26),fill="#47c5ab")
        d.line((x(center),y-8,x(center),y+34),fill="#fff1cf",width=2)
        d.text((x(cut)+6,y+29),f"{cut} samples",fill="#cfebe7",font_size=15)
    d.text((20,597),"White line: fixed picture boundary. Blue/green: independent outgoing/incoming microphones.",fill="#bfe2ee",font_size=15)
    canvas.save(out/"stock-sound-roll.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for k in ("binary","stock","output"):p.add_argument(k,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    originals=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
               checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(original,ordinal) in enumerate(zip(originals,[20,60])):
        p25=out/f"stock{i}-25.mov";pnt=out/f"stock{i}-ntsc.mov"
        prep_video(original,p25,ordinal);nt_reel(p25,pnt);reels.append(pnt)
    sounds=[out/f"mic{i}.wav" for i in range(4)]
    raw=[generate(p,k) for p,k in zip(sounds,[1,19,39,62])]
    hashes={str(p):hashfile(p) for p in [*originals,*reels,*sounds]}
    os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    exe=str(a.binary.resolve())
    # Independently compute the one-frame picture-roll residual.
    base=(2*(samp(6)*30000+1001*SR)+30000)//60000
    assert base==samp(7)+1
    counts={}
    with Kimo(exe=exe,timeout=180) as k:
        c=k.call
        c("new_project",width=W,height=H,fps=FPS)
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
        v,a1,a2=[c("add_track")["track_id"] for _ in range(3)]
        pics=[c("import_media",path=str(p))["asset_id"] for p in reels]
        mics=[c("import_media",path=str(p))["asset_id"] for p in sounds]
        c("pin_original_media",asset_ids=pics+mics)
        groups=[]
        for i,(lo,hi,src,starts) in enumerate([(1,6,1,[501,1801]),(6,12,11,[3001,4001])]):
            pic=c("add_clip",track_id=v,source_type="media",asset_id=pics[i],start=t(lo),duration=t(hi-lo),in_point=t(src))["clip_id"]
            c("set_audio",clip_id=pic,mute=True)
            mm=[]
            for j,track in enumerate([a1,a2]):
                mm.append(c("add_audio_clip",track_id=track,asset_id=mics[2*i+j],start=samp(lo)/SR,duration=(samp(hi)-samp(lo))/SR,in_point=starts[j]/SR)["clip_id"])
            if i: mm.reverse()
            groups.append(c("link_av_clips",picture_clip_id=pic,audio_clip_ids=mm)["group_id"])
        left,right=groups
        c("edit_linked_av",group_id=left,right_group_id=right,kind="roll",delta_frames=1)
        c("set_track",track_id=v,locked=True)
        before=render(c,out,"before");counts["before"]=sound(c,out,"before",base,raw)
        req=dict(left_group_id=left,right_group_id=right,delta_samples=-37)
        reviewed=c("plan_linked_sound_roll",**req)
        assert reviewed["old_cut_sample"]==base and reviewed["new_cut_sample"]==base-37
        try:c("apply_linked_sound_roll",**(req|dict(delta_samples=-36)),expected_plan_sha256=reviewed["plan_sha256"])
        except KimoError as e:assert "stale" in str(e).lower()
        else:raise AssertionError("changed review request accepted")
        c("apply_linked_sound_roll",expected_plan_sha256=reviewed["plan_sha256"],**req)
        same(before,render(c,out,"j"));counts["j"]=sound(c,out,"j",base-37,raw)
        c("undo");counts["undo"]=sound(c,out,"undo",base,raw);same(before,render(c,out,"undo"))
        c("redo");counts["redo"]=sound(c,out,"redo",base-37,raw)
        req["delta_samples"]=160
        reviewed=c("plan_linked_sound_roll",**req)
        assert reviewed["split"]=="L" and reviewed["new_cut_sample"]==base+123
        c("apply_linked_sound_roll",expected_plan_sha256=reviewed["plan_sha256"],**req)
        same(before,render(c,out,"l"));counts["l"]=sound(c,out,"l",base+123,raw)
        c("save_project",path=str(out/"edited.kimo"))
    with Kimo(exe=exe,timeout=180) as k:
        k.call("load_project",path=str(out/"edited.kimo"))
        same(before,render(k.call,out,"reload"));counts["reload"]=sound(k.call,out,"reload",base+123,raw)
    assert all(hashfile(Path(p))==h for p,h in hashes.items())
    panel(out,before,[("Before",base),("J-cut",base-37),("L-cut",base+123)])
    report={"passed":True,"binary_sha256":hashfile(Path(exe)),"source_sha256":hashes,
       "picture_cut_frame":7,"nearest_picture_cut_sample":samp(7),"initial_residual_sound_cut_sample":base,
       "j_cut_sample":base-37,"l_cut_sample":base+123,
       "fixed_complete_rgba_float32_frame_comparisons":44,"fixed_complete_picture_bytes":44*W*H*16,
       "exact_pcm16_codes_by_run":counts,"exact_pcm16_codes":sum(counts.values()),
       "retained_origin_and_channel_order":True,"all_original_bytes_unchanged":True,
       "scope":"Actual conformed CC0 source ordinals; technical original PCM, not a stock soundtrack or comparative software benchmark."}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report))

if __name__=="__main__":
    main()

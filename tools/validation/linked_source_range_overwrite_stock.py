#!/usr/bin/env python3
"""Reviewed three-shot linked overwrite plus a downstream unselected cut;
actual CC0 NTSC picture excerpts and independently authored technical PCM.
Usage: python linked_source_range_overwrite_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import wave

import numpy as np
import OpenEXR
from PIL import Image,ImageDraw
from linked_source_patch_stock import checked_original,prep_video
from linked_sound_roll_stock import nt_reel,generate,t,samp,W,H,FPS,SR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError

ORIGINS=[[501,901],[3500,4500],[8000,9000],[13000,14000]]
SEEDS=[[1,19],[39,62],[73,81],[101,121],[137,151]]


def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()


def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def pictures(c,out,name,ordinals=range(1,15)):
    got={}
    for f in ordinals:
        p=out/f"{name}-{f:03}.exr"
        c("render_float_exr",time=t(f),path=str(p))
        with OpenEXR.File(str(p),separate_channels=True) as ex:
            a=np.stack([ex.channels()[k].pixels for k in "RGBA"],axis=-1)
        assert a.shape==(H,W,4) and a.dtype==np.float32 and np.isfinite(a).all()
        got[f]=a
    return got


def same(a,b):
    assert a.keys()==b.keys() and all(a[f].tobytes()==b[f].tobytes() for f in a)


def boundary(f,d):return (2*(samp(f)*30000+d*1001*SR)+30000)//60000


def sound(c,out,name,raw,edited):
    path=out/f"{name}.wav";c("export_audio",path=str(path))
    with wave.open(str(path),"rb") as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    assert len(got)>=samp(15)
    cut1,cut2=boundary(6,1),boundary(9,-1)
    assert cut1==samp(7)+1 and cut2==samp(8)-1
    exp=np.zeros(got.shape,dtype=np.int32)
    for row,(lo,hi,record) in enumerate([(samp(1),cut1,1),(cut1,cut2,6),(cut2,samp(13),9),(samp(13),samp(15),13)]):
        source_id=4 if row==3 else row
        a,b=[x+lo-samp(record) for x in ORIGINS[row]]
        exp[lo:hi]=raw[source_id][0][a:a+hi-lo].astype(np.int32)+raw[source_id][1][b:b+hi-lo]
    if edited:
        a,b=samp(3),samp(11)
        exp[a:b]=raw[3][0][777:777+b-a].astype(np.int32)+raw[3][1][977:977+b-a]
    exp=(exp.astype(np.float32)/32768*32767).astype("<i2")
    assert np.array_equal(exp,got),f"{name}: independent PCM differs"
    return int(got.size)


def snapshot(c,out,name):
    p=out/f"{name}.kimo";c("save_project",path=str(p));return json.loads(p.read_bytes())


def panel(out,before,after):
    frames=[2,3,7,8,10,11,13]
    sheet=Image.new("RGB",(4*W+30,4*(H+30)+105),"#102138")
    d=ImageDraw.Draw(sheet);d.text((10,8),"KIMO  |  Atomic linked overwrite across two existing cuts",fill="white",font_size=26)
    d.text((10,44),"Real CC0 cameras / replace record [3,11) / retain exterior and downstream picture + sound",fill="#bfe2ee",font_size=16)
    for j,f in enumerate(frames):
        x=6+j%4*(W+6);y=80+j//4*2*(H+30)
        for i,(label,imgs) in enumerate([("Before",before),("After",after)]):
            img=np.clip(imgs[f][:,:,:3],0,1)
            rgb=np.where(img<=.0031308,img*12.92,1.055*np.power(img,1/2.4)-.055)
            yy=y+i*(H+30)
            sheet.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0,1)*255))),(x,yy))
            changed=label=="After" and 3<=f<11
            d.text((x+2,yy+H+4),f"{label} | record {f:02}"+("  REPLACED" if changed else ""),fill="#65e5cf" if changed else "white",font_size=14)
    d.text((10,sheet.height-20),"Two independent microphones: every output PCM16 code checked; future cut and exterior IDs remain immutable.",fill="#bfe2ee",font_size=14)
    sheet.save(out/"linked-range-overwrite-stock.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("binary","stock","output"):p.add_argument(name,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first) in enumerate(zip(orig,[20,60])):
        p25=out/f"stock{i}-25.mov";pnt=out/f"stock{i}-ntsc.mov"
        prep_video(src,p25,first);nt_reel(p25,pnt);reels.append(pnt)
    sounds=[[out/f"mic-{i}-{j}.wav" for j in range(2)]for i in range(5)]
    raw=[[generate(p,k)for p,k in zip(row,seeds)]for row,seeds in zip(sounds,SEEDS)]
    hashes={str(p):sha(p) for p in [*orig,*reels,*[f for row in sounds for f in row]]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    with Kimo(exe=exe,timeout=180) as k:
        c=k.call;new(c);tr=c("add_track")["track_id"];asset=c("import_media",path=str(reels[1]))["asset_id"]
        c("add_clip",track_id=tr,source_type="media",asset_id=asset,start=t(1),duration=t(14),in_point=t(8))
        reference=pictures(c,out,"independent-replacement",range(3,11))
    counts={}
    with Kimo(exe=exe,timeout=240) as k:
        c=k.call;new(c)
        v,x,y,other=[c("add_track")["track_id"] for _ in range(4)]
        c("add_clip",track_id=other,source_type="solid",color=[.1,.2,.3],start=0,duration=t(1));c("set_track",track_id=other,locked=True)
        camera=[c("import_media",path=str(p))["asset_id"] for p in reels]
        mic=[[c("import_media",path=str(p))["asset_id"] for p in row]for row in sounds]
        c("pin_original_media",asset_ids=camera+[m for row in mic for m in row])
        groups=[];ids=[]
        for i,(lo,hi,src) in enumerate([(1,6,2),(6,9,10),(9,13,18),(13,15,23)]):
            pic=c("add_clip",track_id=v,source_type="media",asset_id=camera[0],start=t(lo),duration=t(hi-lo),in_point=t(src))["clip_id"]
            c("set_audio",clip_id=pic,mute=True);c("set_meta",target="clip",id=pic,name=f"incumbent{i}")
            m=[c("add_audio_clip",track_id=tr,asset_id=mic[4 if i==3 else i][j],start=samp(lo)/SR,duration=(samp(hi)-samp(lo))/SR,in_point=ORIGINS[i][j]/SR)["clip_id"] for j,tr in enumerate([x,y])]
            ids.append([pic,*m])
            if i==1:m.reverse()
            groups.append(c("link_av_clips",picture_clip_id=pic,audio_clip_ids=m)["group_id"])
        c("edit_linked_av",group_id=groups[0],right_group_id=groups[1],kind="roll",delta_frames=1)
        c("edit_linked_av",group_id=groups[1],right_group_id=groups[2],kind="roll",delta_frames=-1)
        before=pictures(c,out,"before");counts["before"]=sound(c,out,"before",raw,False)
        prior=snapshot(c,out,"before")
        req=dict(group_ids=groups[:3],template_group_id=groups[1],record_in_frame=3,record_out_frame=11,
            picture=dict(asset_id=camera[1],source_in_frame=10),
            sound_by_track={x:dict(asset_id=mic[3][0],source_in_sample=777),y:dict(asset_id=mic[3][1],source_in_sample=977)})
        plan=c("plan_linked_source_range_overwrite",**req)
        try:c("apply_linked_source_range_overwrite",**(req|dict(record_out_frame=10)),expected_plan_sha256=plan["plan_sha256"])
        except KimoError as e:assert "stale" in str(e)
        else:raise AssertionError("changed approved range accepted")
        res=c("apply_linked_source_range_overwrite",**req,expected_plan_sha256=plan["plan_sha256"])
        assert res["replacement_group_id"]==plan["replacement_group_id"] and res["removed_group_ids"]==[groups[1]]
        assert [g["group_id"] for g in res["retained_exterior_groups"]]==[groups[0],groups[2]]
        after=pictures(c,out,"edited");counts["edited"]=sound(c,out,"edited",raw,True)
        for f,img in after.items():assert img.tobytes()==(reference[f]if 3<=f<11 else before[f]).tobytes(),f
        post=snapshot(c,out,"edited")
        assert prior["editorial"]["av_links"][groups[3]]==post["editorial"]["av_links"][groups[3]]
        by_id=lambda p:{c["id"]:c for t in p["tracks"]for c in t["clips"]}
        u,vv=by_id(prior),by_id(post)
        assert all(u[i]==vv[i] for i in ids[3])
        assert all(i in vv for i in ids[0]+ids[2]) and all(i not in vv for i in ids[1])
        assert u[ids[0][0]]["name"]==vv[ids[0][0]]["name"] and u[ids[2][0]]["name"]==vv[ids[2][0]]["name"]
        c("undo");same(before,pictures(c,out,"undo"));counts["undo"]=sound(c,out,"undo",raw,False)
        c("redo");same(after,pictures(c,out,"redo"));counts["redo"]=sound(c,out,"redo",raw,True)
        c("save_project",path=str(out/"finish.kimo"))
    with Kimo(exe=exe,timeout=180) as k:
        k.call("load_project",path=str(out/"finish.kimo"));same(after,pictures(k.call,out,"reload"));counts["reload"]=sound(k.call,out,"reload",raw,True)
    assert all(sha(Path(p))==h for p,h in hashes.items())
    panel(out,before,after)
    report={"passed":True,"binary_sha256":sha(Path(exe)),"source_hashes":hashes,
        "record_range":[3,11],"original_picture_cut_frames":[7,8],"original_sound_cut_samples":[boundary(6,1),boundary(9,-1)],
        "exterior_group_ids":[groups[0],groups[2]],"downstream_unchanged_group":groups[3],"removed_incumbent_group":groups[1],
        "complete_rgba_float32_comparisons":56,"compared_picture_bytes":56*W*H*16,"exact_pcm16_codes":sum(counts.values()),
        "exact_pcm16_by_run":counts,"stale_refused":True,"original_bytes_unchanged":True}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps(report))
if __name__=="__main__":main()

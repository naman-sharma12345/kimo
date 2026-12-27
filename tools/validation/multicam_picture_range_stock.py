#!/usr/bin/env python3
"""Reviewed multicam picture range on two actual CC0 excerpts and two
independent technical microphone signals. No external audio/music.
Usage: python multicam_picture_range_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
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
from PIL import Image, ImageDraw
from linked_source_patch_stock import checked_original,prep_video
from linked_sound_roll_stock import nt_reel,generate,t,samp,W,H,FPS,SR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError


def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()


def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def pictures(c,out,name,ordinals=range(15)):
    got={}
    for f in ordinals:
        p=out/f"{name}-{f:03}.exr"
        c("render_float_exr",time=t(f),path=str(p))
        with OpenEXR.File(str(p),separate_channels=True) as ex:
            a=np.stack([ex.channels()[k].pixels for k in "RGBA"],axis=-1)
        assert a.shape==(H,W,4) and a.dtype==np.float32 and np.isfinite(a).all()
        got[f]=a
    return got


def assert_same(a,b):
    assert a.keys()==b.keys()
    assert all(a[f].tobytes()==b[f].tobytes() for f in a)


def sound(c,out,label,raw):
    path=out/f"{label}.wav"
    c("export_audio",path=str(path))
    with wave.open(str(path),"rb") as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    n=samp(15);assert len(got)==n
    exp=raw[0][321:321+n].astype(np.int32)+raw[1][777:777+n].astype(np.int32)
    exp=(exp.astype(np.float32)/32768*32767).astype("<i2")
    assert np.array_equal(exp,got),f"{label} sound mismatch"
    return int(got.size)


def snapshot(c,out,n):
    p=out/f"{n}.kimo";c("save_project",path=str(p));return json.loads(p.read_bytes())


def panel(out,before,after):
    fs=[1,3,5,8,9,12]
    sheet=Image.new("RGB",(3*W+55,4*(H+29)+95),"#102138")
    d=ImageDraw.Draw(sheet)
    d.text((10,8),"KIMO  |  Verified multicamera range replacement",fill="white",font_size=28)
    d.text((10,47),"Actual CC0 camera excerpts. Picture-only range [3,9); separate production sound remains fixed.",fill="#bfe2ee",font_size=15)
    for i,f in enumerate(fs):
        x=10+i%3*(W+15); y=78+i//3*2*(H+29)
        for j,(name,images) in enumerate([("Before",before),("After",after)]):
            img=np.clip(images[f][:,:,:3],0,1)
            srgb=np.where(img<=.0031308,img*12.92,1.055*np.power(img,1/2.4)-.055)
            yy=y+j*(H+29)
            sheet.paste(Image.fromarray(np.uint8(np.round(np.clip(srgb,0,1)*255))),(x,yy))
            observed=name=="After" and before[f].tobytes()!=after[f].tobytes()
            d.text((x+2,yy+H+4),f"{name} | record {f:02}"+("  RE-ANGLED" if observed else ""),fill="#65e5cf" if observed else "white",font_size=14)
    sheet.save(out/"multicam-reangle-stock.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("binary","stock","output"):p.add_argument(name,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first) in enumerate(zip(orig,[20,60])):
        p25=out/f"stock{i}-25.mov";pt=out/f"stock{i}-ntsc.mov"
        prep_video(src,p25,first);nt_reel(p25,pt);reels.append(pt)
    sounds=[out/"recorder.wav",out/"independent-mic.wav"];raw=[generate(p,k) for p,k in zip(sounds,[7,19])]
    hashes={str(p):sha(p) for p in [*orig,*reels,*sounds]}
    os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    exe=str(a.binary.resolve())
    with Kimo(exe=exe,timeout=180) as k:
        c=k.call;new(c);tr=c("add_track")["track_id"];asset=c("import_media",path=str(reels[1]))["asset_id"]
        c("add_clip",track_id=tr,source_type="media",asset_id=asset,start=0,duration=t(15),in_point=t(10))
        reference=pictures(c,out,"independent-angle",range(3,9))
    counts={}
    with Kimo(exe=exe,timeout=180) as k:
        c=k.call;new(c);tr=[c("add_track")["track_id"] for _ in range(4)]
        asset=[c("import_media",path=str(p))["asset_id"] for p in [*reels,*sounds]]
        c("pin_original_media",asset_ids=asset)
        clip=[c("add_clip",track_id=tr[i],source_type="media",asset_id=asset[i],start=0,duration=t(15),in_point=t(src))["clip_id"] for i,src in enumerate([2,10])]
        clip.extend(c("add_audio_clip",track_id=tr[i+2],asset_id=asset[i+2],start=0,duration=samp(15)/SR,in_point=src/SR)["clip_id"] for i,src in enumerate([321,777]))
        group=c("add_multicam",angles=clip[:3],audio_angle=2)
        gid=group["multicam_id"];generated=group["track_id"]
        for f,angle in [(5,1),(8,0),(12,1)]:c("switch_angle",multicam_id=gid,t=t(f),angle=angle)
        c("set_track",track_id=tr[3],locked=True)
        before=pictures(c,out,"before");counts["before"]=sound(c,out,"before",raw)
        before_state=snapshot(c,out,"before")
        before_track=next(t for t in before_state["tracks"] if t["id"]==generated)
        bed=before_track["clips"][-1]
        future=before_track["clips"][3]
        req=dict(multicam_id=gid,record_in_frame=3,record_out_frame=9,angle=1)
        plan=c("plan_multicam_picture_range",**req)
        try:c("apply_multicam_picture_range",**(req|dict(record_out_frame=10)),expected_plan_sha256=plan["plan_sha256"])
        except KimoError as e:assert "stale" in str(e)
        else:raise AssertionError("different reviewed range accepted")
        applied=c("apply_multicam_picture_range",**req,expected_plan_sha256=plan["plan_sha256"])
        assert applied["fixed_audio_clip_id"]==bed["id"]
        after=pictures(c,out,"edited");counts["edited"]=sound(c,out,"edited",raw)
        for f,img in after.items():
            expect=reference[f] if 3<=f<9 else before[f]
            assert img.tobytes()==expect.tobytes(),f
        assert before[3].tobytes()!=after[3].tobytes()
        after_state=snapshot(c,out,"edited")
        after_track=next(t for t in after_state["tracks"] if t["id"]==generated)
        assert after_track["clips"][-1]==bed and future in after_track["clips"]
        assert [t for t in before_state["tracks"] if t["id"]!=generated]==[t for t in after_state["tracks"] if t["id"]!=generated]
        c("undo");assert_same(before,pictures(c,out,"undo"));counts["undo"]=sound(c,out,"undo",raw)
        c("redo");assert_same(after,pictures(c,out,"redo"));counts["redo"]=sound(c,out,"redo",raw)
        noop=c("plan_multicam_picture_range",**req);assert not c("apply_multicam_picture_range",**req,expected_plan_sha256=noop["plan_sha256"])["applied"]
        c("save_project",path=str(out/"finish.kimo"))
    with Kimo(exe=exe,timeout=180) as k:
        k.call("load_project",path=str(out/"finish.kimo"));assert_same(after,pictures(k.call,out,"reload"));counts["reload"]=sound(k.call,out,"reload",raw)
    assert all(sha(Path(p))==h for p,h in hashes.items())
    panel(out,before,after)
    report={"passed":True,"binary_sha256":sha(Path(exe)),"source_hashes":hashes,
        "record_range":[3,9],"restored_future_switch_frame":12,"retained_future_clip_id":future["id"],"unchanged_audio_clip_id":bed["id"],
        "complete_image_comparisons":60,"compared_rgba_float32_bytes":60*W*H*16,"exact_pcm16_codes":sum(counts.values()),"exact_codes_by_run":counts,
        "outside_track_and_bed_clip_serialization_exact":True,"stale_refused":True,"no_op_verified":True,"original_bytes_unchanged":True}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps(report))
if __name__=="__main__":main()

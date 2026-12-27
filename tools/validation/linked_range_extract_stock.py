#!/usr/bin/env python3
"""Verify one atomic mixed-track In/Out ripple extract across linked shots.
Real CC0 silent ordinal-conformed camera excerpts, original technical PCM.
Usage: python linked_range_extract_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
Requires official OpenEXR Python SDK, numpy, Pillow, ffmpeg and ffprobe.
"""
import argparse
import json
import os
from pathlib import Path
import sys
import wave

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw
from linked_source_patch_stock import checked_original, prep_video
from linked_sound_roll_stock import nt_reel, generate, hashfile, samp, t, W, H, FPS, SR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError


def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def pics(c,out,label,count):
    data=[]
    for f in range(count):
        path=out/f"{label}-{f:03}.exr"
        c("render_float_exr",time=t(f),path=str(path))
        with OpenEXR.File(str(path),separate_channels=True) as exr:
            a=np.stack([exr.channels()[key].pixels for key in "RGBA"],axis=-1)
        assert a.shape==(H,W,4) and a.dtype==np.float32 and np.isfinite(a).all()
        data.append(a)
    return data


def same(a,b):
    assert len(a)==len(b)
    for i,(x,y)in enumerate(zip(a,b)):
        assert x.tobytes()==y.tobytes(),i
    return len(a)


def picture(c,track,asset,lo,hi,src):
    p=c("add_clip",track_id=track,source_type="media",asset_id=asset,start=t(lo),duration=t(hi-lo),in_point=t(src))["clip_id"]
    c("set_audio",clip_id=p,mute=True)
    return p


def audio(c,tr,asset,lo,hi,src):
    return c("add_audio_clip",track_id=tr,asset_id=asset,start=lo/SR,duration=(hi-lo)/SR,in_point=src/SR)["clip_id"]


def overlay(c,tr,lo,hi):
    p=c("add_clip",track_id=tr,source_type="solid",start=t(lo),duration=t(hi-lo),color=[.08,.16,.25])["clip_id"]
    c("set_property",clip_id=p,property="opacity",value=.125)
    return p


def protected(c,tr):
    c("add_clip",track_id=tr,source_type="solid",start=0,duration=t(1),color=[.18,.29,.42])
    c("set_track",track_id=tr,locked=True)


def source_pcm(raw):
    # All source indices are independent of returned Kimo member fields.
    lo,cut,hi=samp(1),11175,samp(12)
    shift=samp(8)-samp(3)
    assert shift==8008
    out=np.zeros((SR,2),dtype=np.int32)
    spans=[
        (lo,cut,0,501),(lo,cut,1,1801),
        (cut,hi,2,3001+cut-samp(6)),(cut,hi,3,4001+cut-samp(6)),
        (samp(13),samp(18),0,5501),(samp(13),samp(18),1,6501),
        (samp(1)+13,samp(12)-7,4,2150),
    ]
    for a,b,r,ip in spans:out[a:b]+=raw[r][ip:ip+b-a].astype(np.int32)
    return out,np.concatenate((out[:samp(3)],out[samp(8):],np.zeros((shift,2),dtype=np.int32)))


def sound(c,out,label,oracle,last):
    path=out/f"{label}.wav"
    c("export_audio",path=str(path))
    with wave.open(str(path),"rb") as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    assert samp(last)<=len(got)<=samp(last)+1
    expected=(oracle[:len(got)].astype(np.float32)/32768*32767).astype("<i2")
    assert np.array_equal(got,expected),(label,np.flatnonzero(got!=expected)[:20])
    return int(got.size)


def snap(c,out,label):
    p=out/f"{label}.kimo";c("save_project",path=str(p));return json.loads(p.read_text())


def group(c,g):
    return c("inspect_av_links",group_id=g)["groups"][0]


def by_track(g,tr):
    return next(m for m in g["members"]if m["track_id"]==tr)


def panel(out,before,after,report):
    canvas=Image.new("RGB",(1120,705),"#102138");d=ImageDraw.Draw(canvas)
    d.text((18,15),"KIMO  |  Atomic mixed-track ripple extract",fill="white",font_size=30)
    d.text((18,55),"Actual CC0 frame comparison and independently generated PCM, 30000/1001 fps",fill="#bfe2ee",font_size=17)
    def box(img,x,y,label):
        lin=np.clip(img[:,:,:3],0,1)
        rgb=np.where(lin<=.0031308,lin*12.92,1.055*np.power(lin,1/2.4)-.055)
        canvas.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0,1)*255))),(x,y))
        d.text((x,y+H+5),label,fill="white",font_size=15)
    box(before[2],20,91,"Before | record frame 2 (left retained)")
    box(before[5],351,91,"Before | record frame 5 (removed)")
    box(before[8],682,91,"Before | record frame 8 (right retained)")
    box(after[2],20,303,"After | record frame 2 (exact)")
    d.rectangle((351,303,671,483),outline="#f1bc77",width=2)
    d.text((389,368),"5 frames removed",fill="#f1bc77",font_size=26)
    d.text((402,411),"8,008 samples",fill="white",font_size=22)
    box(after[3],682,303,"After | frame 3 = old frame 8 (exact)")
    d.text((20,531),f"{report['complete_rgba_float32_comparisons']} exact entire-frame comparisons",fill="white",font_size=20)
    d.text((20,560),f"{report['exact_pcm16_codes']:,} exact PCM16 channel codes",fill="#65e5cf",font_size=20)
    d.text((20,600),"Source group IDs and downstream edit retained; both microphone clocks stay exact.",fill="#bfe2ee",font_size=17)
    d.text((20,630),"One reviewed operation + undo/redo/reopen; original stock and recorder bytes unchanged.",fill="#bfe2ee",font_size=17)
    canvas.save(out/"linked-range-extract-stock.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for k in ("binary","stock","output"):p.add_argument(k,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate(zip(orig,[20,60])):
        p25=out/f"cam-{i}-25.mov";pnt=out/f"cam-{i}-ntsc.mov"
        prep_video(src,p25,first);nt_reel(p25,pnt);reels.append(pnt)
    wavs=[out/f"recorder-{i}.wav"for i in range(5)]
    raw=[generate(p,k)for p,k in zip(wavs,[1,19,39,62,7])]
    original,expected=source_pcm(raw)
    hashes={str(p):hashfile(p)for p in [*orig,*reels,*wavs]}
    os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    exe=str(a.binary.resolve());counts={};comparisons=0
    # Independent explicit after-timeline, no link, range-extract, or split
    # command at all: direct original picture ordinal placements.
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c)
        v,gr,prot=[c("add_track")["track_id"]for _ in range(3)]
        cam=[c("import_media",path=str(p))["asset_id"]for p in reels]
        for asset,lo,hi,src in [(0,1,3,2),(1,3,7,13),(0,8,13,4)]:
            picture(c,v,cam[asset],lo,hi,src)
        overlay(c,gr,2,6);protected(c,prot)
        reference=pics(c,out,"independent-expected",13)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c)
        v,x,y,fx,gr,prot=[c("add_track")["track_id"]for _ in range(6)]
        protected(c,prot)
        cam=[c("import_media",path=str(p))["asset_id"]for p in reels]
        mic=[c("import_media",path=str(p))["asset_id"]for p in wavs]
        c("pin_original_media",asset_ids=cam+mic)
        groups=[]
        for a0,b0,lo,hi,src,s0,s1 in [(0,0,1,6,2,501,1801),(1,2,6,12,11,3001,4001),(0,0,13,18,4,5501,6501)]:
            p=picture(c,v,cam[a0],lo,hi,src)
            m=[audio(c,tr,mic[b0+i],samp(lo),samp(hi),src0)for i,(tr,src0)in enumerate(zip([x,y],[s0,s1]))]
            if a0:m.reverse()
            groups.append(c("link_av_clips",picture_clip_id=p,audio_clip_ids=m)["group_id"])
        c("edit_linked_av",group_id=groups[0],right_group_id=groups[1],kind="roll",delta_frames=1)
        q=dict(left_group_id=groups[0],right_group_id=groups[1],delta_samples=-37)
        pl=c("plan_linked_sound_roll",**q);c("apply_linked_sound_roll",**q,expected_plan_sha256=pl["plan_sha256"])
        standalone=audio(c,fx,mic[4],samp(1)+13,samp(12)-7,2150)
        c("set_meta",target="clip",id=standalone,name="standalone")
        graphic=overlay(c,gr,2,11)
        old=[group(c,g)for g in groups]
        prior=snap(c,out,"before")
        before=pics(c,out,"before",18);counts["before"]=sound(c,out,"before",original,18)
        req=dict(start_frame=3,end_frame=8,track_ids=[v,x,y,fx,gr],marker_mode="preserve",boundary_mode="split")
        for changed,error in [(dict(end_frame=7),"integral 48 kHz"),(dict(start_frame=2,end_frame=7),"mismatched J/L"),(dict(track_ids=[v,x,fx,gr]),"scope"),(dict(boundary_mode="whole"),"range boundary")]:
            p=c("plan_linked_range_extract",**(req|changed))
            assert not p["admissible"] and error in p["blocker"],p
        p=c("plan_linked_range_extract",**req)
        assert p["admissible"],p
        try:c("apply_linked_range_extract",**(req|dict(start_frame=2)),expected_plan_sha256=p["plan_sha256"])
        except KimoError as e:assert "stale" in str(e)
        else:raise AssertionError("stale reviewed request accepted")
        result=c("apply_linked_range_extract",**req,expected_plan_sha256=p["plan_sha256"])
        assert result["changes"]==p["changes"] and result["removed_samples"]==8008
        assert result["changes"]["modified_group_ids"]==groups[:2] and result["changes"]["moved_group_ids"]==groups[2:]
        assert result["changes"]["created_clips"]==2
        for tr in [x,y]:
            l,r,last=[by_track(group(c,g),tr)for g in groups]
            a0,b0,c0=[by_track(g,tr)for g in old]
            assert [l["clip_id"],r["clip_id"],last["clip_id"]]==[a0["clip_id"],b0["clip_id"],c0["clip_id"]]
            assert l["start_tick"]==a0["start_tick"] and l["source_in_tick"]==a0["source_in_tick"]
            assert l["end_sample"]==r["start_sample"]==samp(3)
            assert r["source_in_sample"]==b0["source_in_sample"]+samp(8)-b0["start_sample"]
            assert last["start_sample"]==c0["start_sample"]-8008 and last["source_in_tick"]==c0["source_in_tick"]
        after=pics(c,out,"after",13)
        comparisons+=same(after,before[:3]+before[8:])
        comparisons+=same(after,reference)
        counts["after"]=sound(c,out,"after",expected,13)
        post=snap(c,out,"after")
        lookup=lambda j,tr:next(t for t in j["tracks"]if t["id"]==tr)
        assert lookup(prior,prot)==lookup(post,prot)
        fx_clips=lookup(post,fx)["clips"];gr_clips=lookup(post,gr)["clips"]
        assert len(fx_clips)==len(gr_clips)==2 and fx_clips[0]["id"]==standalone and gr_clips[0]["id"]==graphic
        assert fx_clips[0]["name"]=="standalone" and not fx_clips[1].get("name")
        c("undo");comparisons+=same(before,pics(c,out,"undo",18));counts["undo"]=sound(c,out,"undo",original,18)
        c("redo");comparisons+=same(after,pics(c,out,"redo",13));counts["redo"]=sound(c,out,"redo",expected,13)
        c("save_project",path=str(out/"finish.kimo"))
    with Kimo(exe=exe,timeout=180)as k:
        c=k.call;c("load_project",path=str(out/"finish.kimo"))
        comparisons+=same(after,pics(c,out,"reloaded",13));counts["reload"]=sound(c,out,"reloaded",expected,13)
    assert all(hashfile(Path(p))==h for p,h in hashes.items())
    report=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=hashes,
        removed_frame_range=[3,8],removed_native_samples=8008,
        existing_j_cut_sample=11175,complete_rgba_float32_comparisons=comparisons,
        compared_picture_bytes=comparisons*W*H*16,exact_pcm16_codes=sum(counts.values()),exact_pcm16_by_run=counts,
        preserved_group_ids=groups,independent_source_picture_and_pcm_oracles=True,
        locked_excluded_track_unchanged=True,typed_refusals_and_stale=True,original_bytes_unchanged=True)
    panel(out,before,after,report)
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps(report))


if __name__=="__main__":main()

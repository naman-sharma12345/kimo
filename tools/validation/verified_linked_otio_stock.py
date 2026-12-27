#!/usr/bin/env python3
"""Native dual-system OTIO export/import with an actual independent ASWF SDK
roundtrip. Real CC0 camera excerpts and newly authored technical PCM only.
Usage: python verified_linked_otio_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR
Requires official OpenTimelineIO and OpenEXR Python SDKs, numpy/Pillow.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys

import numpy as np
import opentimelineio as otio
from PIL import Image,ImageDraw
from linked_source_patch_stock import checked_original,prep_video
from linked_sound_roll_stock import nt_reel,generate,render,sound,t,samp,W,H,FPS,SR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError
PROFILE="kimo_linked_av_v1"


def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()


def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def bind(c,paths):
    ids=[c("import_media",path=str(p))["asset_id"] for p in paths]
    c("pin_original_media",asset_ids=ids)
    b={f"studio://offline/reel{i}":{"asset_id":a,"sha256":sha(p)}for i,(a,p)in enumerate(zip(ids,paths))}
    return ids,b


def same(a,b):
    assert len(a)==len(b)
    assert all(x.tobytes()==y.tobytes() for x,y in zip(a,b))


def check_sdk(timeline,old_cut):
    assert len(timeline.tracks)==3
    # Standard SDK range_of_child_at_index is independent of the Kimo tick
    # metadata; prove each ordinary source range and projected record cursor.
    expected=[[(1,7,2),(7,12,12)],
              [(samp(1),old_cut,501),(old_cut,samp(12),3001+old_cut-samp(6))],
              [(samp(1),old_cut,1801),(old_cut,samp(12),4001+old_cut-samp(6))]]
    observations=[]
    for i,track in enumerate(timeline.tracks):
        assert track.kind==(otio.schema.TrackKind.Video if i==0 else otio.schema.TrackKind.Audio)
        role_rate=FPS if i==0 else SR
        got=[]
        for j,c in enumerate(track):
            rr=track.range_of_child_at_index(j)
            if isinstance(c,otio.schema.Gap):
                assert c.source_range.start_time.value==0
                continue
            assert isinstance(c,otio.schema.Clip)
            sr=c.source_range
            # Explicit role units (all clips on each track share this rate).
            assert rr.start_time.rate==role_rate and rr.duration.rate==role_rate
            assert sr.duration.rate==role_rate and sr.start_time.rate==role_rate
            assert abs(rr.start_time.value-round(rr.start_time.value))<1e-9
            assert abs(rr.duration.value-round(rr.duration.value))<1e-9
            start=int(round(rr.start_time.value));end=start+int(round(rr.duration.value));source=int(sr.start_time.value)
            meta=dict(c.metadata[PROFILE])
            assert int(meta["group"])==len(got)
            assert c.media_reference.target_url.startswith("studio://offline/")
            got.append((start,end,source))
            observations.append(dict(track=i,group=int(meta["group"]),record_start=start,record_end=end,native_source_in=source,role_rate=role_rate,
                                     start_tick=str(meta["start_tick"]),end_tick=str(meta["end_tick"]),source_in_tick=str(meta["source_in_tick"])))
        assert got==expected[i],(i,got,expected[i])
    return observations


def panel(out,before,after,proof):
    sheet=Image.new("RGB",(1000,720),"#102138")
    d=ImageDraw.Draw(sheet)
    d.text((20,15),"KIMO  |  Verified linked OTIO turnover",fill="white",font_size=30)
    d.text((20,55),f"Actual ASWF OpenTimelineIO {proof['official_otio_version']} round-trip / native source pins + exact mic samples",fill="#c2e6ef",font_size=16)
    for i,fs in enumerate([5,6]):
        for j,imgs in enumerate([before,after]):
            img=np.clip(imgs[fs][:,:,:3],0,1)
            rgb=np.where(img<=.0031308,img*12.92,1.055*np.power(img,1/2.4)-.055)
            x=12+i*(W+15);y=90+j*(H+25)
            sheet.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0.,1.)*255))),(x,y))
            d.text((x+2,y+H+4),f"{'Native source' if j==0 else 'Relocated SDK import'} | record frame {fs+1}",fill="white",font_size=14)
    d.text((690,120),"Picture frame rate",fill="#bfe2ee",font_size=17)
    d.text((690,150),"30000 / 1001",fill="white",font_size=24)
    d.text((690,205),"Sound lattice",fill="#bfe2ee",font_size=17)
    d.text((690,235),"48,000 Hz",fill="white",font_size=24)
    d.text((690,292),"Native J-cut",fill="#bfe2ee",font_size=17)
    d.text((690,323),"11,175 samples",fill="#65e5cf",font_size=24)
    d.text((690,378),"Picture boundary fixed",fill="#bfe2ee",font_size=17)
    d.text((690,410),"Frame 7",fill="white",font_size=24)
    d.text((22,535),"Standard SDK picture/audio roles independently checked",fill="white",font_size=24)
    for row,(label,col) in enumerate([("Picture cut", "#f1bc77"),("Microphone A","#65e5cf"),("Microphone B","#65e5cf")]):
        y=580+row*33;d.text((22,y),label,fill=col,font_size=16)
        x0,x1=225,950; center=samp(7);position=center if row==0 else proof["sound_cut_sample"]
        cut=x0+round((position-(center-120))/240*(x1-x0))
        d.rectangle((x0,y,x1,y+16),fill="#207b95");d.rectangle((cut,y,x1,y+16),fill=col);d.line((cut,y-3,cut,y+19),fill="white",width=2)
    sheet.save(out/"linked-otio-stock.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("binary","stock","output"):p.add_argument(name,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate(zip(orig,[20,60])):
        p25=out/f"stock{i}-25.mov";pnt=out/f"stock{i}-ntsc.mov"
        prep_video(src,p25,first);nt_reel(p25,pnt);reels.append(pnt)
    sounds=[out/f"microphone-{i}.wav" for i in range(4)]
    raw=[generate(p,k) for p,k in zip(sounds,[1,19,39,62])]
    paths=reels+sounds
    hashes={str(p):sha(p)for p in [*orig,*paths]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    edge=(2*(samp(6)*30000+1001*SR)+30000)//60000-37
    assert edge==11175
    counts={}
    with Kimo(exe=exe,timeout=240) as k:
        c=k.call;new(c);v,x,y=[c("add_track",name=n)["track_id"] for n in ["camera","micA","micB"]]
        ids,b=bind(c,paths);groups=[]
        for row,(lo,hi,src,starts)in enumerate([(1,6,2,[501,1801]),(6,12,11,[3001,4001])]):
            pic=c("add_clip",track_id=v,source_type="media",asset_id=ids[row],start=t(lo),duration=t(hi-lo),in_point=t(src))["clip_id"]
            c("set_audio",clip_id=pic,mute=True)
            m=[c("add_audio_clip",track_id=tr,asset_id=ids[2+2*row+j],start=samp(lo)/SR,duration=(samp(hi)-samp(lo))/SR,in_point=starts[j]/SR)["clip_id"] for j,tr in enumerate([x,y])]
            if row:m.reverse()
            groups.append(c("link_av_clips",picture_clip_id=pic,audio_clip_ids=m)["group_id"])
        c("edit_linked_av",group_id=groups[0],right_group_id=groups[1],kind="roll",delta_frames=1)
        req=dict(left_group_id=groups[0],right_group_id=groups[1],delta_samples=-37)
        plan=c("plan_linked_sound_roll",**req);c("apply_linked_sound_roll",**req,expected_plan_sha256=plan["plan_sha256"])
        before=render(c,out,"source");counts["source"]=sound(c,out,"source",edge,raw)
        old=[c("inspect_av_links",group_id=g)["groups"][0] for g in groups]
        content=c("export_verified_linked_otio",group_ids=groups,bindings=b)["content"]
        (out/"native-export.otio").write_text(content)
    timeline=otio.adapters.read_from_string(content,"otio_json")
    observed=check_sdk(timeline,edge)
    reserialized=otio.adapters.write_to_string(timeline,"otio_json")
    (out/"official-sdk.otio").write_text(reserialized)
    assert check_sdk(otio.adapters.read_from_string(reserialized,"otio_json"),edge)==observed
    relocation=out/"relocated";relocation.mkdir()
    copied=[Path(shutil.copyfile(p,relocation/f"source-{i}{p.suffix}"))for i,p in enumerate(paths)]
    assert all(sha(a)==sha(b)for a,b in zip(paths,copied))
    with Kimo(exe=exe,timeout=240) as k:
        c=k.call;new(c);c("add_track",name="camera")
        _,bindings=bind(c,copied)
        doc=json.loads(reserialized)
        changed=json.loads(reserialized)
        cl=changed["tracks"]["children"][1]["children"][1]
        cl["source_range"]["start_time"]["value"]+=1
        try:c("plan_verified_linked_otio",content=json.dumps(changed),bindings=bindings)
        except KimoError as e:assert "disagree" in str(e)
        else:raise AssertionError("contradictory standard OTIO accepted")
        del doc["tracks"]["children"][1]["children"][1]["metadata"][PROFILE]
        try:c("plan_verified_linked_otio",content=json.dumps(doc),bindings=bindings)
        except KimoError:pass
        else:raise AssertionError("stripped dual-system linkage accepted")
        req=dict(content=reserialized,bindings=bindings)
        plan=c("plan_verified_linked_otio",**req)
        result=c("import_verified_linked_otio",**req,expected_plan_sha256=plan["plan_sha256"])
        assert plan["group_ids"]==result["group_ids"]
        for i,g in enumerate(result["group_ids"]):
            now=c("inspect_av_links",group_id=g)["groups"][0]
            for j,tid in enumerate([v,x,y]):
                left=next(m for m in old[i]["members"]if m["track_id"]==tid)
                right=next(m for m in now["members"]if m["track_id"]==result["tracks"][j]["track_id"])
                for key in ["picture","start_tick","end_tick","source_in_tick","start_sample","end_sample","source_in_sample"]:assert left[key]==right[key],key
        after=render(c,out,"import");same(before,after);counts["import"]=sound(c,out,"import",edge,raw)
        c("undo");assert c("inspect_av_links")["groups"]==[]
        c("redo");same(before,render(c,out,"redo"));counts["redo"]=sound(c,out,"redo",edge,raw)
        c("save_project",path=str(out/"linked-import.kimo"))
    with Kimo(exe=exe,timeout=180) as k:
        k.call("load_project",path=str(out/"linked-import.kimo"));same(before,render(k.call,out,"reload"));counts["reload"]=sound(k.call,out,"reload",edge,raw)
    assert all(sha(Path(p))==h for p,h in hashes.items())
    proof=dict(passed=True,binary_sha256=sha(Path(exe)),official_otio_version=otio.__version__,source_hashes=hashes,
       standard_sdk_ranges=observed,picture_cut_frame=7,sound_cut_sample=edge,exact_tick_fields_preserved=True,
       complete_rgba_float32_comparisons=33,compared_picture_bytes=33*W*H*16,exact_pcm16_codes=sum(counts.values()),
       exact_codes_by_run=counts,relocated_originals_byte_identical=True,stripped_and_contradictory_ranges_refused=True,
       original_source_hashes_unchanged=True)
    panel(out,before,after,proof)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(proof))


if __name__=="__main__":main()

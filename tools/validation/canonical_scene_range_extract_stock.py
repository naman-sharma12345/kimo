#!/usr/bin/env python3
"""Actual canonical scene ripple through repeated nested project placements.
Real CC0 silent source ordinals and original independently generated PCM.
Usage: python canonical_scene_range_extract_stock.py KIMO-MCP STOCK OUTPUT
Requires official OpenEXR SDK, ffmpeg, ffprobe, numpy and Pillow.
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
from linked_sound_roll_stock import nt_reel,generate,hashfile,samp,t,W,H,FPS,SR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError

END=75
KEEP={"before":{4,5,10,15,25,39,40,50,60},"after":{4,5,15,25,39,40,45,50,60}}
PARENT_COLOR=[.15,.6,.22]
PROTECTED_COLOR=[.2,.3,.4]


def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def spans(after):
    # Explicit independent record intervals -> old scene intervals. No source
    # map from the Kimo receipt is used to generate expected media addresses.
    return ([(0,5,0),(5,10,10),(15,20,10),(20,25,0),(25,30,10),
             (35,40,0),(40,45,10),(55,60,0),(60,65,10)]
        if after else [(0,15,0),(15,20,10),(20,25,0),(25,35,5),(35,50,0),(55,65,0)])


def pic(f,after):
    if 50<=f<55:return ("parent-solid",0)
    if 70<=f<75:return ("protected",0)
    for a,b,ip in spans(after):
        if a<=f<b:
            u=ip+f-a
            return ("cam0",u+2) if u<7 else ("cam1",10+u-7)
    return ("empty",0)


def direct_reference(c,reels,after):
    new(c);tr=c("add_track")["track_id"]
    cameras=[c("import_media",path=str(p))["asset_id"]for p in reels]
    lo=0
    while lo<END:
        kind,origin=pic(lo,after);hi=lo+1
        while hi<END:
            k,s=pic(hi,after)
            if k!=kind or (kind.startswith("cam")and s!=origin+hi-lo):break
            hi+=1
        if kind.startswith("cam"):
            x=c("add_clip",track_id=tr,source_type="media",asset_id=cameras[int(kind[-1])],start=t(lo),duration=t(hi-lo),in_point=t(origin))["clip_id"]
            c("set_audio",clip_id=x,mute=True)
        elif kind!="empty":
            c("add_clip",track_id=tr,source_type="solid",start=t(lo),duration=t(hi-lo),color=PARENT_COLOR if kind=="parent-solid"else PROTECTED_COLOR)
        lo=hi


def pcm_oracles(raw):
    scene=raw[0][401:401+samp(15)].astype(np.int32).copy()
    scene[17:samp(15)-33]+=raw[1][901:901+samp(15)-50].astype(np.int32)
    results=[]
    for after in [False,True]:
        record=np.zeros((samp(END),2),dtype=np.int32)
        for a,b,ip in spans(after):
            length=samp(b)-samp(a)
            record[samp(a):samp(b)]=scene[samp(ip):samp(ip)+length]
        results.append((record.astype(np.float32)/32768*32767).astype("<i2"))
    return results


def sound(c,out,label,oracle):
    file=out/f"{label}.wav";c("export_audio",path=str(file))
    with wave.open(str(file),"rb")as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    assert got.shape==oracle.shape,(label,got.shape,oracle.shape)
    assert np.array_equal(got,oracle),(label,np.flatnonzero(got!=oracle)[:20])
    return int(got.size)


def image(path):
    with OpenEXR.File(str(path),separate_channels=True)as exr:
        a=np.stack([exr.channels()[k].pixels for k in "RGBA"],axis=-1)
    assert a.shape==(H,W,4)and a.dtype==np.float32 and np.isfinite(a).all()
    return a


def pictures(c,out,label,reference=None):
    # Stream each entire native RGBA image; only keep a few actual panels in
    # addition to all reference frames and per-frame exact byte hashes.
    hashes=[]
    for f in range(END):
        path=out/f"{label}-{f:03}.exr"
        c("render_float_exr",time=t(f),path=str(path))
        a=image(path);raw=a.tobytes()
        if reference is not None:
            expected=image(out/f"{reference}-{f:03}.exr")
            if raw!=expected.tobytes():
                raise AssertionError(f"{label} frame {f}: max float error {np.max(np.abs(a-expected))}, {np.count_nonzero(a.view(np.uint32)!=expected.view(np.uint32))} changed channel words")
            if f not in KEEP.get(label,set()):path.unlink()
        hashes.append(hashlib.sha256(raw).hexdigest())
    return hashes


def source(c,name,count):
    q=c("create_sequence_source",name=name,track_count=count)
    return q["sequence_id"],q["track_ids"]


def edit(c,source_id,ops):
    return c("edit_sequence_source",sequence_id=source_id,edits=[dict(tool=k,args=v)for k,v in ops])


def place(c,seq,tr,record,source_in,dur,parent=None):
    a=dict(sequence_id=seq,track_id=tr,start=t(record),source_in=t(source_in),duration=t(dur))
    if parent is not None:a["parent_sequence_id"]=parent
    return c("place_sequence_instance",**a)["clip_id"]


def snap(c,out,label):
    path=out/f"{label}.kimo";c("save_project",path=str(path));return json.loads(path.read_text())


def draw_panel(out,report):
    canvas=Image.new("RGB",(1120,790),"#102138")
    d=ImageDraw.Draw(canvas)
    d.text((18,16),"KIMO  |  One authored scene edit, all nested uses conformed",fill="white",font_size=27)
    d.text((18,53),"Real CC0 originals / exact native picture and independent recorder PCM",fill="#bfe2ee",font_size=17)
    def tile(label,f,x,y,text):
        a=image(out/f"{label}-{f:03}.exr")[:,:,:3]
        v=np.clip(a,0,1);rgb=np.where(v<=.0031308,v*12.92,1.055*np.power(v,1/2.4)-.055)
        canvas.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0,1)*255))),(x,y))
        d.text((x,y+H+4),text,fill="white",font_size=15)
    tile("before",5,20,88,"Before | full scene record 5")
    tile("before",15,352,88,"Before | after-only address")
    tile("before",40,684,88,"Before | nested assembly record 40")
    tile("after",5,20,300,"After | full scene record 5")
    tile("after",15,352,300,"After | same record, same source frame")
    tile("after",40,684,300,"After | nested scene cut also applied")
    d.text((20,523),"One source cut [5, 10)  /  8,008 native samples  /  seven authored usages",fill="white",font_size=21)
    d.text((20,558),f"{report['complete_rgba_float32_comparisons']} complete frame comparisons; {report['exact_pcm16_codes']:,} exact PCM16 channel codes",fill="#65e5cf",font_size=18)
    d.text((20,592),"Master record starts stay fixed. Shortened instances open explicit record gaps.",fill="#bfe2ee",font_size=17)
    for label,items,y in [("Before",[(0,15),(15,20),(20,25),(25,35),(35,55),(55,65)],640),
                          ("After",[(0,10),(15,20),(20,25),(25,30),(35,55),(55,65)],695)]:
        d.text((20,y+2),label,fill="white",font_size=17)
        x0=130;unit=12
        for i,(a,b)in enumerate(items):
            d.rectangle((x0+a*unit,y,x0+b*unit-2,y+22),fill="#217f9b"if i<4 else "#58aa90")
        d.rectangle((x0+70*unit,y,x0+75*unit,y+22),fill="#f1bc77")
        for t0 in [0,15,25,35,55,70]:
            d.text((x0+t0*unit,y+24),str(t0),font_size=12,fill="#d3e8e9")
    canvas.save(out/"canonical-scene-range-extract-stock.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","output"):p.add_argument(n,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate(zip(orig,[20,60])):
        p25=out/f"cam{i}-25.mov";pnt=out/f"cam{i}-ntsc.mov"
        prep_video(src,p25,first);nt_reel(p25,pnt);reels.append(pnt)
    wavs=[out/"boom.wav",out/"lav.wav"];raw=[generate(p,k)for p,k in zip(wavs,[1,19])]
    original,expected=pcm_oracles(raw)
    hashes={str(p):hashfile(p)for p in [*orig,*reels,*wavs]}
    os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    exe=str(a.binary.resolve());counts={};image_hashes={}
    for after in [False,True]:
        with Kimo(exe=exe,timeout=240)as k:
            c=k.call;direct_reference(c,reels,after)
            ref="reference-after"if after else"reference-before"
            image_hashes[ref]=pictures(c,out,ref)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c)
        assets=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*wavs]]
        c("pin_original_media",asset_ids=assets)
        scene,tracks=source(c,"Scene A",3)
        made=edit(c,scene,[
            ("add_clip",dict(track_id=tracks[0],source_type="media",asset_id=assets[0],start=0,duration=t(7),in_point=t(2))),
            ("add_clip",dict(track_id=tracks[0],source_type="media",asset_id=assets[1],start=t(7),duration=t(8),in_point=t(10))),
            ("add_audio_clip",dict(track_id=tracks[1],asset_id=assets[2],start=0,duration=samp(15)/SR,in_point=401/SR)),
            ("add_audio_clip",dict(track_id=tracks[2],asset_id=assets[3],start=17/SR,duration=(samp(15)-50)/SR,in_point=901/SR)),
        ])
        clip_ids=[v["clip_id"]for v in made["results"]]
        edit(c,scene,[("set_audio",dict(clip_id=p,mute=True))for p in clip_ids[:2]])
        parent,pt=source(c,"Assembly",2)
        inside=place(c,scene,pt[0],0,0,15,parent)
        edit(c,parent,[("add_clip",dict(track_id=pt[1],source_type="solid",start=t(15),duration=t(5),color=PARENT_COLOR))])
        root,protected=[c("add_track")["track_id"]for _ in range(2)]
        c("add_clip",track_id=protected,source_type="solid",start=t(70),duration=t(5),color=PROTECTED_COLOR)
        c("set_track",track_id=protected,locked=True)
        full,after_only,before_only,starts_in=[place(c,scene,root,r,i,d)for r,i,d in [(0,0,15),(15,10,5),(20,0,5),(25,5,10)]]
        pa,pb=place(c,parent,root,35,0,20),place(c,parent,root,55,0,10)
        c("add_marker",time=t(34),name="Master record anchor")
        c("save_sequence_revision",sequence_id=scene,label="before")
        c("save_sequence_revision",sequence_id=parent,label="assembly-before")
        prior=snap(c,out,"before")
        image_hashes["before"]=pictures(c,out,"before","reference-before");counts["before"]=sound(c,out,"before",original)
        req=dict(sequence_id=scene,instance_policy="conform_source_windows",start_frame=5,end_frame=10,track_ids=tracks,boundary_mode="split",marker_mode="preserve")
        p=c("plan_linked_range_extract",**(req|dict(start_frame=4)))
        assert not p["admissible"]and "sample lattice"in p["blocker"]
        p=c("plan_linked_range_extract",**req);assert p["admissible"],p
        try:c("apply_linked_range_extract",**(req|dict(end_frame=15)),expected_plan_sha256=p["plan_sha256"])
        except KimoError as e:assert "stale"in str(e)
        else:raise AssertionError("stale review accepted")
        r=c("apply_linked_range_extract",**req,expected_plan_sha256=p["plan_sha256"])
        assert p["changes"]==r["changes"]
        q=r["changes"];assert q["removed_native_samples"]==8008 and q["source_changes"]["created_clips"]==2
        assert len(q["instance_windows"])==7
        data=snap(c,out,"after")
        assert data["editorial"]["sequence_versions"]==prior["editorial"]["sequence_versions"]
        assert data["markers"]==prior["markers"]
        check_tracks=lambda q,tr:next(v for v in q["tracks"]if v["id"]==tr)
        assert check_tracks(data,protected)==check_tracks(prior,protected)
        rootclips={c["id"]:c for c in check_tracks(data,root)["clips"]}
        for cid,start,ip,dur in [(full,0,0,10),(after_only,15,5,5),(before_only,20,0,5),
                                 (starts_in,25,5,5),(pa,35,0,20),(pb,55,0,10)]:
            x=rootclips[cid]
            assert (x["start"],x["in_point"],x["duration"])==(t(start),t(ip),t(dur))
        for sc in [scene,parent]:
            assert data["editorial"]["sequences"][sc]["revision"]==prior["editorial"]["sequences"][sc]["revision"]+1
        kid=data["editorial"]["sequences"][parent]["tracks"][0]["clips"][0]
        assert kid["id"]==inside and kid["duration"]==t(10)
        image_hashes["after"]=pictures(c,out,"after","reference-after");counts["after"]=sound(c,out,"after",expected)
        c("undo");image_hashes["undo"]=pictures(c,out,"undo","reference-before");counts["undo"]=sound(c,out,"undo",original)
        c("redo");image_hashes["redo"]=pictures(c,out,"redo","reference-after");counts["redo"]=sound(c,out,"redo",expected)
        c("save_project",path=str(out/"edited-nested.kimo"))
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"edited-nested.kimo"))
        image_hashes["reload"]=pictures(c,out,"reload","reference-after");counts["reload"]=sound(c,out,"reload",expected)
    assert all(hashfile(Path(p))==h for p,h in hashes.items())
    assert image_hashes["before"]==image_hashes["undo"]==image_hashes["reference-before"]
    assert image_hashes["after"]==image_hashes["redo"]==image_hashes["reload"]==image_hashes["reference-after"]
    report=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=hashes,
        source_removed_half_open_frames=[5,10],removed_native_samples=8008,
        complete_rgba_float32_comparisons=END*5,compared_picture_bytes=END*5*W*H*16,
        exact_pcm16_codes=sum(counts.values()),exact_pcm16_codes_by_run=counts,
        full_frame_hashes=image_hashes,instance_usage_count=7,record_anchors_preserved=True,
        source_and_parent_revision_increment_once=True,immutable_saved_revision_unchanged=True,
        pinned_sources_unchanged=True,typed_refusals=True,independent_flat_reference_and_pcm_oracle=True)
    draw_panel(out,report)
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps({k:v for k,v in report.items()if k!="full_frame_hashes"}))


if __name__=="__main__":main()

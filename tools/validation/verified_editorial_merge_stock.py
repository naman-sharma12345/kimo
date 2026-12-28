#!/usr/bin/env python3
"""Actual reviewed three-way film edit merge using two independent saved branches.
Real CC0 silent source ordinals and original test PCM. No music or DAW claims.
Usage: python verified_editorial_merge_stock.py KIMO-MCP STOCK-DIR OUTPUT-DIR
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
END=35


def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def track(c,name):return c("add_track",name=name)["track_id"]


def picture(c,tr,asset,a,b,ip):
    q=c("add_clip",track_id=tr,source_type="media",asset_id=asset,start=t(a),duration=t(b-a),in_point=t(ip))["clip_id"]
    c("set_audio",clip_id=q,mute=True);return q


def audio(c,tr,asset,a,b,ip):
    return c("add_audio_clip",track_id=tr,asset_id=asset,start=samp(a)/SR,duration=(samp(b)-samp(a))/SR,in_point=ip/SR)["clip_id"]


def solid(c,tr,a,b,color,opacity):
    q=c("add_clip",track_id=tr,source_type="solid",start=t(a),duration=t(b-a),color=color)["clip_id"]
    c("set_property",clip_id=q,property="opacity",value=opacity);return q


def snap(c,out,label):
    p=out/f"{label}.kimo";c("save_project",path=str(p));return json.loads(p.read_text())


def direct(c,reels,merged):
    new(c);v,o,protected=[track(c,n)for n in ["Independent native direct picture","Ordered overlap","Record anchor"]]
    cams=[c("import_media",path=str(p))["asset_id"]for p in reels]
    seg=[(0,1,7,2),(1,7,10,12)]
    seg+=([(0,10,12,4),(1,12,19,11),(1,19,22,11),(0,25,27,2),(1,27,35,12)] if merged else
          [(0,10,16,4),(1,16,22,8),(0,25,30,2),(1,30,35,15)])
    for i,a,b,ip in seg:picture(c,v,cams[i],a,b,ip)
    solid(c,o,4,7,[.3,.1,.2],.45 if merged else .2);solid(c,o,2,6,[.1,.45,.12],.3)
    solid(c,protected,0,1,[.2,.3,.4],1.)


def pcm(raw,merged):
    out=np.zeros((samp(END),2),dtype=np.int32);cut=11175
    spans=[(samp(1),cut,0,501),(samp(1),cut,1,1801),
           (cut,samp(10),2,3001+cut-samp(6)),(cut,samp(10),3,4001+cut-samp(6)),
           (samp(25),samp(35),6,321),(samp(25),samp(35),7,777)]
    spans+=([(samp(10),samp(12),0,5501),(samp(10),samp(12),1,6501),
              (samp(12),samp(19),4,777),(samp(12),samp(19),5,977),
              (samp(19),samp(22),2,7501+samp(19)-samp(16)),(samp(19),samp(22),3,8501+samp(19)-samp(16))] if merged else
            [(samp(10),samp(16),0,5501),(samp(10),samp(16),1,6501),
             (samp(16),samp(22),2,7501),(samp(16),samp(22),3,8501)])
    for a,b,i,ip in spans:out[a:b]+=raw[i][ip:ip+b-a].astype(np.int32)
    return (out.astype(np.float32)/32768*32767).astype("<i2")


def sound(c,out,label,expected):
    file=out/f"{label}.wav";c("export_audio",path=str(file))
    with wave.open(str(file),"rb")as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    assert got.shape==expected.shape,(label,got.shape,expected.shape)
    assert np.array_equal(got,expected),(label,np.flatnonzero(got!=expected)[:20])
    return int(got.size)


def image(path):
    with OpenEXR.File(str(path),separate_channels=True)as f:a=np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1)
    assert a.shape==(H,W,4)and a.dtype==np.float32 and np.isfinite(a).all()
    return a


def frames(c,out,label,ref=None):
    hashes=[]
    for f in range(END):
        path=out/f"{label}-{f:03}.exr";c("render_float_exr",time=t(f),path=str(path))
        a=image(path);raw=a.tobytes()
        if ref:
            e=image(out/f"{ref}-{f:03}.exr")
            assert raw==e.tobytes(),(label,f,float(np.max(np.abs(a-e))))
            if label not in ("current","merged") or f not in {4,5,12,13,19,27,29}:path.unlink()
        hashes.append(hashlib.sha256(raw).hexdigest())
    return hashes


def panel(out,proof):
    im=Image.new("RGB",(1120,788),"#102138");d=ImageDraw.Draw(im)
    d.text((18,14),"KIMO  |  Two editors, one verified film project",font_size=30,fill="white")
    d.text((18,52),"Actual CC0 original picture and independently generated native microphone PCM",font_size=17,fill="#bfe2ee")
    def tile(label,f,x,y,text):
        a=np.clip(image(out/f"{label}-{f:03}.exr")[:,:,:3],0,1)
        rgb=np.where(a<=.0031308,a*12.92,1.055*np.power(a,1/2.4)-.055)
        im.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0,1)*255))),(x,y))
        d.text((x,y+H+4),text,font_size=15,fill="white")
    tile("current",5,20,91,"Editor A | ordered overlay + dialogue edit")
    tile("current",12,352,91,"Editor A | old shot")
    tile("current",27,684,91,"Editor A | original multicam angle")
    tile("merged",5,20,303,"Merged | both graphic edits, sound cut kept")
    tile("merged",12,352,303,"Merged | Editor B cross-shot replacement")
    tile("merged",27,684,303,"Merged | Editor B multicam re-angle")
    d.text((20,532),f"{proof['complete_rgba_float32_comparisons']} exact full-frame comparisons / {proof['exact_pcm16_codes']:,} native PCM16 channel codes",font_size=20,fill="#65e5cf")
    d.text((20,568),"One atomic merge, not a clip sort: current dual-system J cut and fixed multicam mic bed preserved.",font_size=16,fill="#bfe2ee")
    x0=135;unit=26
    blue,neutral,green="#207b95","#557794","#58aa90"
    before_tail=[(10,16,neutral),(16,22,neutral),(25,30,neutral),(30,35,neutral)]
    incoming_tail=[(10,12,neutral),(12,19,green),(19,22,neutral),(25,27,neutral),(27,35,green)]
    rows=[("Current",625,[(1,7,blue),(7,10,blue),*before_tail]),
          ("Incoming edit",672,[(1,6,neutral),(6,10,neutral),*incoming_tail]),
          ("Merged",719,[(1,7,blue),(7,10,blue),*incoming_tail])]
    for label,y,segments in rows:
        d.text((20,y+2),label,font_size=16,fill="white")
        for a,b,color in segments:d.rectangle((x0+a*unit,y,x0+b*unit-2,y+22),fill=color)
        for f in sorted({v for a,b,_ in segments for v in (a,b)}):
            d.text((x0+f*unit,y+24),str(f),fill="#d3e8e9",font_size=12)
    im.save(out/"verified-editorial-merge-stock.png")


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","output"):p.add_argument(n,type=Path)
    a=p.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    originals=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
               checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate(zip(originals,[20,60])):
        old=out/f"cam{i}-25.mov";nt=out/f"cam{i}-ntsc.mov"
        prep_video(src,old,first);nt_reel(old,nt);reels.append(nt)
    wavs=[out/f"recorder-{i}.wav"for i in range(8)]
    raw=[generate(p,k)for p,k in zip(wavs,[1,19,39,62,73,81,7,13])]
    before_pcm,after_pcm=pcm(raw,False),pcm(raw,True)
    hashes={str(p):hashfile(p)for p in [*originals,*reels,*wavs]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    images={};counts={}
    for after in [False,True]:
        label="reference-after"if after else"reference-before"
        with Kimo(exe=exe,timeout=240)as k:
            direct(k.call,reels,after);images[label]=frames(k.call,out,label)
    base=out/"common.kimo";incoming=out/"incoming.kimo";conflict=out/"conflicting.kimo"
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c)
        ids=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*wavs]];c("pin_original_media",asset_ids=ids)
        v,x,y,o,protected=[track(c,n)for n in ["Picture","Boom","Lav","Unsorted overlay stack","Protected record"]]
        late=solid(c,o,4,7,[.3,.1,.2],.2);early=solid(c,o,2,6,[.1,.45,.12],.2)
        solid(c,protected,0,1,[.2,.3,.4],1.);c("set_track",track_id=protected,locked=True)
        groups=[]
        for i,(cam,row,lo,hi,src,u,w)in enumerate([(0,2,1,6,2,501,1801),(1,4,6,10,11,3001,4001),(0,2,10,16,4,5501,6501),(1,4,16,22,8,7501,8501)]):
            p=picture(c,v,ids[cam],lo,hi,src);m=[audio(c,tr,ids[row+j],lo,hi,ip)for j,(tr,ip)in enumerate(zip([x,y],[u,w]))]
            if i==1:m.reverse()
            groups.append(c("link_av_clips",picture_clip_id=p,audio_clip_ids=m)["group_id"])
        angle0,angle1,rec,external=[track(c,n)for n in ["Angle A","Angle B","Recorder original","Independent outside mic"]]
        m=[picture(c,angle0,ids[0],25,35,2),picture(c,angle1,ids[1],25,35,10),audio(c,rec,ids[8],25,35,321)]
        audio(c,external,ids[9],25,35,777);c("set_track",track_id=external,locked=True)
        mc=c("add_multicam",angles=m,audio_angle=2)["multicam_id"];c("switch_angle",multicam_id=mc,t=t(30),angle=1)
        c("add_marker",time=t(23),name="Record anchor")
        base_data=snap(c,out,"common")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(base))
        q=dict(group_ids=groups[2:],template_group_id=groups[2],record_in_frame=12,record_out_frame=19,
               picture=dict(asset_id=ids[1],source_in_frame=11),
               sound_by_track={x:dict(asset_id=ids[6],source_in_sample=777),y:dict(asset_id=ids[7],source_in_sample=977)})
        p=c("plan_linked_source_range_overwrite",**q);replacement=c("apply_linked_source_range_overwrite",**q,expected_plan_sha256=p["plan_sha256"])["replacement_group_id"]
        q=dict(multicam_id=mc,record_in_frame=27,record_out_frame=31,angle=1)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        c("set_property",clip_id=late,property="opacity",value=.45)
        theirs=snap(c,out,"incoming")
    with Kimo(exe=exe,timeout=180)as k:
        c=k.call;c("load_project",path=str(base));c("edit_linked_av",group_id=groups[0],kind="slip",delta_frames=1)
        snap(c,out,"conflicting")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(base))
        c("edit_linked_av",group_id=groups[0],right_group_id=groups[1],kind="roll",delta_frames=1)
        q=dict(left_group_id=groups[0],right_group_id=groups[1],delta_samples=-37)
        p=c("plan_linked_sound_roll",**q);c("apply_linked_sound_roll",**q,expected_plan_sha256=p["plan_sha256"])
        c("set_property",clip_id=early,property="opacity",value=.3)
        ours=snap(c,out,"current")
        images["current"]=frames(c,out,"current","reference-before");counts["current"]=sound(c,out,"current",before_pcm)
        req=dict(base="file:"+str(base),theirs="file:"+str(incoming),merge_profile="verified_editorial",on_conflict="fail")
        p=c("project_merge",**(req|dict(theirs="file:"+str(conflict))),dry_run=True)
        assert not p["admissible"]and"coherent unit"in p["blocker"],p
        p=c("project_merge",**req,dry_run=True);assert p["admissible"],p
        old=incoming.read_bytes();incoming.write_bytes(old+b"\n")
        try:c("project_merge",**req,expected_plan_sha256=p["plan_sha256"])
        except KimoError as e:assert "stale"in str(e)
        else:raise AssertionError("changed reviewed branch accepted")
        incoming.write_bytes(old);p=c("project_merge",**req,dry_run=True)
        old=wavs[4].read_bytes();wavs[4].write_bytes(old[:-1]+bytes([old[-1]^1]))
        try:c("project_merge",**req,expected_plan_sha256=p["plan_sha256"])
        except KimoError as e:assert "identity"in str(e)
        else:raise AssertionError("changed original accepted")
        wavs[4].write_bytes(old);p=c("project_merge",**req,dry_run=True)
        r=c("project_merge",**req,expected_plan_sha256=p["plan_sha256"])
        assert p["changes"]==r["changes"]
        after=snap(c,out,"merged")
        for g in groups[:2]:assert after["editorial"]["av_links"][g]==ours["editorial"]["av_links"][g]
        for g in [*groups[2:],replacement]:assert after["editorial"]["av_links"][g]==theirs["editorial"]["av_links"][g]
        assert after["editorial"]["multicams"][mc]==theirs["editorial"]["multicams"][mc]
        tr=lambda p,i:next(t for t in p["tracks"]if t["id"]==i)
        assert tr(after,external)==tr(base_data,external)and tr(after,protected)==tr(base_data,protected)
        stack=tr(after,o)["clips"]
        assert [v["id"]for v in stack]==[late,early]
        assert [v["props"]["opacity"]["base"]for v in stack]==[.45,.3]
        assert after["markers"]==base_data["markers"]
        images["merged"]=frames(c,out,"merged","reference-after");counts["merged"]=sound(c,out,"merged",after_pcm)
        c("undo");images["undo"]=frames(c,out,"undo","reference-before");counts["undo"]=sound(c,out,"undo",before_pcm)
        c("redo");images["redo"]=frames(c,out,"redo","reference-after");counts["redo"]=sound(c,out,"redo",after_pcm)
        c("save_project",path=str(out/"merged-master.kimo"))
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"merged-master.kimo"));images["reload"]=frames(c,out,"reload","reference-after");counts["reload"]=sound(c,out,"reload",after_pcm)
    assert all(hashfile(Path(p))==h for p,h in hashes.items())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=hashes,
        complete_rgba_float32_comparisons=END*5,compared_picture_bytes=END*5*W*H*16,
        exact_pcm16_codes=sum(counts.values()),exact_pcm16_codes_by_run=counts,complete_frame_hashes=images,
        coherent_current_linked_groups=groups[:2],incoming_retained_groups=groups[2:],incoming_replacement=replacement,
        committed_multicam_recipe_merged=True,fixed_mic_bed_and_excluded_tracks_unchanged=True,
        authored_overlay_stacking_order_preserved=True,stale_file_pin_and_real_unit_conflicts_refused=True,
        original_bytes_unchanged=True,independent_flat_reference_and_pcm_oracle=True)
    panel(out,proof);(out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({k:v for k,v in proof.items()if k!="complete_frame_hashes"}))


if __name__=="__main__":main()

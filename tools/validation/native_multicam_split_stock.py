#!/usr/bin/env python3
"""Actual Kimo reviewed managed multicam razor with unrelated simultaneous
48k PCM below and above, translucent overlay, exact odd-phase 96k sound.
Original and re-angled picture references are ordinary flat edits of CC0 stock.
Usage: python native_multicam_split_stock.py KIMO-MCP STOCK-DIR NEW-OUT [--preview]
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import numpy as np
from PIL import Image,ImageDraw

from native_multicam_recorder_slip_stock import (
    AVAIL,END,FPS,H,INITIAL,W,Kimo,bwf,checked_original,direct,hashfile,image,
    new,nt_reel,oracle,prep_video,protect,refuse,samp,snap,sound,t,PROJECT_SAMPLES
)
from native_multicam_record_resize_stock import pictures,segments
from native_multicam_camera_replace_stock import display

A,B=4701,9403
SPLIT=7
REANGLED=[(0,1,4),(1,4,8),(2,8,13)]
CAPTURE={4,7,8}

def overlay(c,track,*,end_frame=END):
    clip=c("add_clip",track_id=track,source_type="solid",start=0.,duration=t(end_frame),color=[.2,.05,.15])["clip_id"]
    c("set_property",clip_id=clip,property="opacity",value=.23)
    c("set_property",clip_id=clip,property="scale",value=.67)
    return clip

def external_audio(c,asset,track,first,*,end_frame=END):
    clip=c("add_audio_clip",asset_id=asset,track_id=track,start=0.,duration=samp(end_frame)/48000,in_point=first/48000,volume=.5)["clip_id"]
    c("set_native_pcm_clock",clip_id=clip);return clip

def independent_picture(c,reels,cuts):
    direct(c,reels,cuts)
    track=c("add_track",name="Unchanged translucent overlay")["track_id"]
    overlay(c,track)

def stacked_oracle(raw):
    _,boom,radio=oracle(*raw[:2],A,B)
    n=samp(END);lo,hi=samp(1),samp(13)
    actual=np.zeros((2,PROJECT_SAMPLES),dtype="<f4")
    # Actual native mixer puts samples into shared dst in track + clip
    # order. Independently round each source contribution to f32 before
    # adding, then preserve the left/right track order around the razor.
    lower=(raw[2][117:117+n]*np.sqrt(.5)).astype("<f4")*np.float32(.5)
    upper=(raw[3][319:319+n]*np.sqrt(.5)).astype("<f4")*np.float32(.5)
    actual[:,:n]+=lower[None,:]
    actual[:,lo:hi]+=boom;actual[:,lo:hi]+=radio
    actual[:,:n]+=upper[None,:]
    assert np.max(np.abs(actual))<.5
    return actual

def panel(out,proof):
    canvas=Image.new("RGB",(1034,785),"#111b28");d=ImageDraw.Draw(canvas)
    d.text((20,13),"KIMO / Razor a managed multicamera reel without a seam",font_size=27,fill="white")
    d.text((20,51),"CC0 stock + independently written native recorder PCM + unchanged overlay",font_size=17,fill="#b3d1dd")
    for col,(label,title)in enumerate([("assembled","Original managed reel"),("split","Razor at record frame 7"),("reangled","Re-angle left and right separately")]):
        x=20+334*col;d.text((x,91),title,font_size=16,fill="white")
        for row,frame in enumerate([4,8]):
            y=120+211*row;canvas.paste(display(out/f"{label}-{frame:02d}.exr"),(x,y))
            d.text((x,y+184),f"Record frame {frame}",font_size=15,fill="#b3d1dd")
        rows=REANGLED if label=="reangled" else INITIAL
        for i,lo,hi in rows:
            d.rectangle((x+lo*22,551,x+hi*22-1,572),fill=["#498783","#af7955","#6b77a3"][i])
        if label!="assembled":d.line((x+SPLIT*22,543,x+SPLIT*22,580),fill="white",width=3)
        d.text((x,590),"One reel" if label=="assembled" else "Left + right managed reels",font_size=15,fill="#90e2cc")
    d.text((20,640),"Razor-only output is bit-identical to the original, including the actual unrelated overlay.",font_size=18,fill="white")
    d.text((20,673),f"48 kHz record-sample seam: {proof['record_sample_seam']:,} | Native 96 kHz RF source retains odd phase.",font_size=17,fill="#b3d1dd")
    d.text((20,726),f"{proof['exact_complete_f32_frames']} whole F32 frames   /   {proof['exact_pcm16_codes']:,} exact PCM16 codes",font_size=21,fill="#90e2cc")
    d.text((20,757),"Two independently editable source-angle inventories; no ripple, resampling reset or automatic sync.",font_size=15,fill="#b3d1dd")
    canvas.save(out/"native-multicam-split-stock.png")

def preview(out):
    width,height=1032,366;dest=out/"native-multicam-split-preview.mp4";data=bytearray()
    for frame in range(END):
        tile=Image.new("RGB",(width,height),"#111b28");d=ImageDraw.Draw(tile)
        d.text((20,12),"KIMO / Split the reel, preserve the edit",font_size=29,fill="white")
        d.text((20,52),f"Record frame {frame:02d} | 29.97 fps native frame samples shown at 4 fps",font_size=16,fill="#b3d1dd")
        for col,(label,title,rows)in enumerate([("assembled","Original managed reel",INITIAL),("split","Two reels, same picture",INITIAL),("reangled","Independently re-angled reels",REANGLED)]):
            x=20+334*col;tile.paste(display(out/f"{label}-{frame:02d}.exr"),(x,84));d.text((x,274),title,font_size=16,fill="white")
            for angle,lo,hi in rows:
                d.rectangle((x+lo*22,311,x+hi*22-1,330),fill=["#498783","#af7955","#6b77a3"][angle])
            if label!="assembled":d.line((x+SPLIT*22,306,x+SPLIT*22,338),fill="#efb56c",width=3)
            d.line((x+frame*22+11,305,x+frame*22+11,337),fill="white",width=2)
        d.text((20,343),"Actual native FLOAT32 stock frames, display-only transfer. Silent inspection clip.",font_size=14,fill="#b3d1dd")
        data.extend(tile.tobytes())
    subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s",f"{width}x{height}","-r","4","-i","pipe:0","-an","-c:v","libx264","-threads:v","1","-crf","17","-pix_fmt","yuv420p","-movflags","+faststart",str(dest)],input=data,check=True)
    m=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames","-show_entries","stream=codec_type,nb_read_frames:format=duration","-of","json",str(dest)]))
    assert len(m["streams"])==1 and m["streams"][0]["codec_type"]=="video"and int(m["streams"][0]["nb_read_frames"])==END
    assert abs(float(m["format"]["duration"])-END/4)<.001
    return dict(filename=dest.name,sha256=hashfile(dest),duration_seconds=END/4,actual_native_frame_triptychs=END,audio=False)

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for k in ["binary","stock","output"]:p.add_argument(k,type=Path)
    p.add_argument("--preview",action="store_true");a=p.parse_args()
    out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,k)in enumerate([(orig[0],20),(orig[1],60),(orig[0],120)]):
        tmp=out/f"cam{i}-25.mov";nt=out/f"cam{i}-ntsc.mov";prep_video(src,tmp,k);nt_reel(tmp,nt);reels.append(nt)
    wavs=[out/x for x in ["boom48.wav","radio96.wav","below48.wav","above48.wav"]]
    raw=[bwf(wavs[i],rate,seed,role)for i,(rate,seed,role)in enumerate([(48000,7,"BOOM"),(96000,19,"RADIO"),(48000,37,"BELOW"),(48000,43,"ABOVE")])]
    wavwant=stacked_oracle(raw);sources={str(p):hashfile(p)for p in [*orig,*reels,*wavs]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    states={};audio={}
    def compare(c,label,ref):
        keep=range(END) if a.preview and label in ("assembled","split","reangled") else CAPTURE if label in ("assembled","split","reangled") else ()
        states[label]=pictures(c,out,label,ref,keep);audio[label]=sound(c,out,label,wavwant)
    for label,cuts in [("flat-base",INITIAL),("flat-reangled",REANGLED)]:
        with Kimo(exe=exe,timeout=240)as k:independent_picture(k.call,reels,cuts);pictures(k.call,out,label)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);protect(c)
        ids=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*wavs]];c("pin_original_media",asset_ids=ids)
        lower=c("add_track",name="Unrelated lower native PCM")["track_id"];external_audio(c,ids[5],lower,117);c("set_track",track_id=lower,locked=True)
        req=dict(record_in_frame=1,record_out_frame=13,cameras=[
            dict(role=r,asset_id=ids[i],record_in_frame=lo,record_out_frame=hi,source_in_frame=src)
            for i,(r,(lo,hi,src))in enumerate(zip(["wide","side","reverse"],AVAIL))],
            sound=[dict(role=r,asset_id=ids[3+i],source_in_sample=origin,source_clock="native_wave",source_rate_hz=rate)
            for i,(r,origin,rate)in enumerate([("boom",A,48000),("radio",B,96000)])],picture_segments=segments(INITIAL))
        p=c("plan_native_multicam_assembly",**req);assembly=c("apply_native_multicam_assembly",**req,expected_plan_sha256=p["plan_sha256"]);g=assembly["multicam_id"];tr=assembly["track_id"]
        top=c("add_track",name="Unrelated upper native PCM and overlay")["track_id"];overlay(c,top);external_audio(c,ids[6],top,319);c("set_track",track_id=top,locked=True)
        before=snap(c,out,"assembled");compare(c,"assembled","flat-base")
        assert before["kimo"]["schema_version"]==26
        req=dict(multicam_id=g,split_record_frame=SPLIT)
        plan="plan_multicam_split";apply="apply_multicam_split"
        refuse(c,plan,"strictly interior",**(req|{"split_record_frame":1}))
        c("set_track",track_id=tr,locked=True);refuse(c,plan,"locked",**req);c("set_track",track_id=tr,locked=False)
        c("set_track_mix",track_id=tr,gain_db=-2);refuse(c,plan,"managed mixer",**req);c("set_track_mix",track_id=tr,gain_db=0)
        p=c(plan,**req);assert p["split_record_sample"]==samp(SPLIT)
        refuse(c,apply,"stale",**(req|{"split_record_frame":8}),expected_plan_sha256=p["plan_sha256"])
        path=wavs[1];stamp=path.stat();d=path.read_bytes()
        try:
            path.write_bytes(d[:-1]+bytes([d[-1]^1]));os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
            refuse(c,apply,"identity",**req,expected_plan_sha256=p["plan_sha256"])
        finally:path.write_bytes(d);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        r=c(apply,**req,expected_plan_sha256=p["plan_sha256"]);right=r["right"]["multicam_id"];rt=r["right"]["track_id"]
        after=snap(c,out,"split");assert after["kimo"]["schema_version"]==27
        assert [t["id"]for t in after["tracks"]]==[before["tracks"][0]["id"],lower,tr,rt,top]
        assert after["tracks"][:2]==before["tracks"][:2]and after["tracks"][-1]==before["tracks"][-1]
        assert r["left"]["picture_segments"][0]["clip_id"]==assembly["picture_segments"][0]["clip_id"]
        assert r["right"]["picture_segments"][1]["clip_id"]==assembly["picture_segments"][2]["clip_id"]
        assert r["right"]["picture_segments"][0]["clip_id"]!=r["left"]["picture_segments"][1]["clip_id"]
        for i,s0 in enumerate([A,B]):
            s1=s0+(samp(SPLIT)-samp(1))*(i+1)
            assert r["left"]["fixed_audio_clips"][i]["native_source_out_sample"]==s1==r["right"]["fixed_audio_clips"][i]["native_source_in_sample"]
            assert r["left"]["fixed_audio_clips"][i]["clip_id"]==assembly["fixed_audio_clips"][i]["clip_id"]
        assert r["right"]["fixed_audio_clips"][1]["native_source_in_sample"]%2==1
        compare(c,"split","flat-base");c("undo");compare(c,"undo","flat-base");c("redo");compare(c,"redo","flat-base")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"split.kimo"));compare(c,"reopened","flat-base")
        q=dict(multicam_id=g,record_in_frame=4,record_out_frame=5,angle=1)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        left=snap(c,out,"left-reangled");assert left["tracks"][3]==after["tracks"][3]
        q=dict(multicam_id=right,record_in_frame=8,record_out_frame=9,angle=2)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        both=snap(c,out,"reangled");assert both["tracks"][2]==left["tracks"][2]
        compare(c,"reangled","flat-reangled")
        c("load_project",path=str(out/"assembled.kimo"))
        merge=c("project_merge",base="file:"+str(out/"assembled.kimo"),theirs="file:"+str(out/"split.kimo"),merge_profile="verified_editorial",on_conflict="fail",dry_run=True)
        assert not merge["admissible"]and "identical root track IDs"in merge["blocker"]
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    for label in ("split","undo","redo","reopened"):assert states[label]==states["assembled"]
    assert [i for i,(x,y)in enumerate(zip(states["assembled"],states["reangled"]))if x!=y]==[4,8]
    assert all(v["float32_bit_mismatches"]==0 for v in audio.values())
    pcm=hashfile(out/"assembled-mix.f32");assert all(hashfile(out/f"{label}-mix.f32")==pcm for label in states)
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=sources,fps=FPS,exact_complete_f32_frames=END*len(states),
       complete_picture_bytes=END*len(states)*W*H*16,exact_pcm16_codes=sum(x["pcm16_codes"]for x in audio.values()),
       float32_max_abs=max(x["float32_max_abs"]for x in audio.values()),float32_bit_mismatches=sum(x["float32_bit_mismatches"]for x in audio.values()),
       complete_f32_rgba_hashes=states,split_record_frame=SPLIT,record_sample_seam=samp(SPLIT),
       right_native_source_origins=[A+samp(SPLIT)-samp(1),B+2*(samp(SPLIT)-samp(1))],
       original_and_split_and_reangled_audio_bit_identical=True,unrelated_audible_tracks_above_and_below=True,translucent_overlay_verified=True,
       independent_reangles_changed_record_frames=[4,8],originals_unchanged=True,stale_lock_mixer_source_merge_refusals=True,
       source_credit="Mount Hood (Pastelitodepapa) and speedboat (bellergy), CC0; original technical PCM only.")
    panel(out,proof)
    if a.preview:proof["preview"]=preview(out)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({k:v for k,v in proof.items()if k!="complete_f32_rgba_hashes"}))

if __name__=="__main__":main()

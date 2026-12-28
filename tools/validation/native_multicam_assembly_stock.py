#!/usr/bin/env python3
"""Actual staggered native multicamera DAILIES assembly witness.

Two licensed CC0 stock originals provide three controlled independent takes,
not genuinely simultaneous synchronized shots. Two original technical PCM
signals provide separate recorder anchors; no music or inferred sync.
Usage: python native_multicam_assembly_stock.py KIMO-MCP STOCK-DIR OUTPUT-DIR
"""
import argparse
import hashlib
import json
import os
import subprocess
from pathlib import Path
import sys
import wave
import numpy as np
import OpenEXR
from PIL import Image, ImageDraw
from linked_source_patch_stock import checked_original, prep_video
from linked_sound_roll_stock import nt_reel, generate, hashfile, samp, t, W, H, FPS, SR

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo, KimoError

END=20
AVAILABLE=[(0,9,2),(6,15,5),(13,21,7)]
INITIAL=[(0,1,7),(1,7,14),(2,14,19)]
REANGLE=[(0,1,6),(1,6,14),(2,14,19)]
MIC_ORIGINS=[321,777]

def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})

def protect(c):
    tid=c("add_track",name="Protected exterior")["track_id"]
    for a,b,col in [(0,1,[.2,.1,.3]),(19,20,[.4,.3,.1])]:
        c("add_clip",track_id=tid,source_type="solid",start=t(a),duration=t(b-a),color=col)
    c("set_track",track_id=tid,locked=True)
    return tid

def picture(c,tr,asset,a,b,ip):
    q=c("add_clip",track_id=tr,source_type="media",asset_id=asset,start=t(a),duration=t(b-a),in_point=t(ip))["clip_id"]
    c("set_audio",clip_id=q,mute=True)

def direct(c,reels,segments):
    new(c);protect(c)
    tr=c("add_track",name="Independent flat direct picture")["track_id"]
    assets=[c("import_media",path=str(p))["asset_id"]for p in reels]
    for angle,a,b in segments:
        start,_,src=AVAILABLE[angle]
        picture(c,tr,assets[angle],a,b,src+a-start)

def snap(c,out,label):
    p=out/f"{label}.kimo";c("save_project",path=str(p))
    return json.loads(p.read_text())

def image(path):
    with OpenEXR.File(str(path),separate_channels=True)as f:a=np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1)
    assert a.shape==(H,W,4)and a.dtype==np.float32 and np.isfinite(a).all()
    return a

KEEP={1,6,13,15,18}
def frames(c,out,label,ref=None):
    hashes=[]
    for f in range(END):
        path=out/f"{label}-{f:03}.exr";c("render_float_exr",time=t(f),path=str(path))
        a=image(path);b=a.tobytes()
        if ref:
            e=image(out/f"{ref}-{f:03}.exr")
            assert b==e.tobytes(),(label,f,float(np.max(np.abs(a-e))))
            if label not in ("assembled","reangled")or f not in KEEP:path.unlink()
        hashes.append(hashlib.sha256(b).hexdigest())
    return hashes

def pcm(raw):
    x=np.zeros((samp(END),2),dtype=np.int32)
    lo,hi=samp(1),samp(19)
    assert (lo,hi)==(1602,30430)
    for v,ip in zip(raw,MIC_ORIGINS):x[lo:hi]+=v[ip:ip+hi-lo].astype("i4")
    return (x.astype(np.float32)/32768*32767).astype("<i2")

def sound(c,out,label,expected):
    path=out/f"{label}.wav";c("export_audio",path=str(path))
    with wave.open(str(path),"rb")as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,2,SR)
        got=np.frombuffer(w.readframes(w.getnframes()),dtype="<i2").reshape(-1,2)
    assert got.shape==expected.shape,(label,got.shape,expected.shape)
    assert np.array_equal(got,expected),(label,np.flatnonzero(got!=expected)[:10])
    return int(got.size)

def refuse(c,cmd,why,**a):
    try:c(cmd,**a)
    except KimoError as e:assert why in str(e),(cmd,why,str(e))
    else:raise AssertionError(f"{cmd} accepted {why}")

def fixed(p,g):
    keys=p["editorial"]["multicams"][g]["generated_ids"]
    ids=[keys["audio"],keys["audio:4"]]
    return [next(q for tr in p["tracks"]for q in tr["clips"]if q["id"]==i)for i in ids]

def cross_guard(exe,out):
    # Actual independent ordinary source with two missing native PTS
    # ordinals, enrolled by W27 original-native VFR mode. No simulated
    # registry flag; the asset's real immutable evidence must be admitted.
    path=out/"cross-guard-original-vfr.mp4"
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","lavfi","-i","testsrc2=s=96x64:r=25:d=1.2",
        "-vf",r"select=not(eq(n\,4)+eq(n\,12)),setsar=1","-filter_threads","1","-an","-c:v","libx264","-qp","0","-g","1","-bf","0",
        "-pix_fmt","yuv420p","-threads:v","1","-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709",
        "-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-chroma_sample_location","left",
        "-enc_time_base","1:1000","-video_track_timescale","1000","-fps_mode","passthrough",str(path)],check=True)
    with Kimo(exe=exe,timeout=180)as k:
        c=k.call;c("new_project",width=W,height=H,fps=FPS,render_quality="legacy")
        vfr=c("import_media",path=str(path))["asset_id"]
        camera=c("import_media",path=str(out/"cam1-ntsc.mov"))["asset_id"]
        sound_id=c("import_media",path=str(out/"boom.wav"))["asset_id"]
        c("pin_original_media",asset_ids=[camera,sound_id])
        enrolled=c("set_original_vfr_conform",asset_id=vfr,enabled=True)
        assert enrolled["original_native_vfr"] and enrolled["native_frames"]==28 and enrolled["exclusive_end_tick"]==1200
        before=snap(c,out,"cross-guard-before")
        req=dict(record_in_frame=0,record_out_frame=5,
            cameras=[dict(role=role,asset_id=a,record_in_frame=0,record_out_frame=5,source_in_frame=0)
                     for role,a in [("variable-original",vfr),("constant-original",camera)]],
            sound=[dict(role="recorder",asset_id=sound_id,source_in_sample=0)],
            picture_segments=[dict(angle=0,record_in_frame=0,record_out_frame=2),dict(angle=1,record_in_frame=2,record_out_frame=5)])
        try:c("plan_native_multicam_assembly",**req)
        except KimoError as e:
            error=str(e);assert "registered native VFR original" in error,error
        else:raise AssertionError("registered original-native VFR camera admitted into strict CFR assembly")
        after=snap(c,out,"cross-guard-after")
        assert before==after,"cross-profile refusal changed the project"
    proof=dict(passed=True,original_native_vfr_enrollment=enrolled,refusal=error,project_unchanged=True,original_sha256=hashfile(path))
    (out/"cross-guard.json").write_text(json.dumps(proof,indent=2)+"\n")
    return proof

def panel(out,p):
    im=Image.new("RGB",(1120,870),"#102138");d=ImageDraw.Draw(im)
    d.text((18,14),"KIMO  |  Staggered multicamera dailies",font_size=30,fill="white")
    d.text((18,51),"Three controlled real CC0 stock takes; two independent original production-test PCM recorders",font_size=17,fill="#bfe2ee")
    def tile(label,f,x,y,caption):
        a=np.clip(image(out/f"{label}-{f:03}.exr")[:,:,:3],0,1)
        rgb=np.where(a<=.0031308,a*12.92,1.055*np.power(a,1/2.4)-.055)
        im.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0,1)*255))),(x,y))
        d.text((x,y+H+4),caption,font_size=15,fill="white")
    tile("assembled",6,20,85,"Original selection | frame 6")
    tile("reangled",6,352,85,"Reviewed re-angle | frame 6")
    tile("reangled",15,684,85,"Future camera selection preserved | frame 15")
    d.text((20,292),"Camera availability is staggered, not forced into a common overlap.",font_size=20,fill="white")
    x0=200;unit=41
    cols=["#207b95","#58aa90","#8755a5"]
    def bar(y,segments):
        for a,b,color in segments:d.rectangle((x0+a*unit,y,x0+b*unit,y+27),fill=color)
    for i,(label,(a,b,_))in enumerate(zip(["Wide take","Side take","Reverse take"],AVAILABLE)):
        y=345+i*49;d.text((20,y+3),label,font_size=18,fill="white");bar(y,[(a,b,cols[i])])
        d.text((x0+a*unit+5,y+4),f"[{a}, {b})",font_size=15,fill="white")
    for i,(label,segments)in enumerate([("Assembled",INITIAL),("Re-angled",REANGLE)]):
        y=508+i*50;d.text((20,y+3),label,font_size=18,fill="white")
        bar(y,[(a,b,cols[k])for k,a,b in segments])
        for k,a,b in segments:d.text((x0+a*unit+5,y+4),f"[{a}, {b})",font_size=15,fill="white")
    for i,(label,src)in enumerate(zip(["Boom recorder","Radio recorder"],MIC_ORIGINS)):
        y=622+i*49;d.text((20,y+3),label,font_size=18,fill="white")
        bar(y,[(1,19,"#9a7445")]);d.text((x0+unit+8,y+4),f"Record samples [1602, 30430); independent source starts {src}",font_size=16,fill="white")
    d.text((20,734),f"{p['complete_rgba_float32_comparisons']} exact full-frame comparisons | {p['exact_pcm16_codes']:,} exact PCM16 codes",font_size=21,fill="#65e5cf")
    d.text((20,773),"Picture and both sound strips verified through re-angle, undo, redo, reopen and separate saved branch merge.",font_size=16,fill="#bfe2ee")
    d.text((20,803),"Controlled stock take mapping, not a claim of automatically inferred physical camera sync.",font_size=16,fill="#bfe2ee")
    im.save(out/"native-multicam-stock.png")

def main():
    ap=argparse.ArgumentParser();ap.add_argument("binary",type=Path);ap.add_argument("stock",type=Path);ap.add_argument("output",type=Path);a=ap.parse_args()
    out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    originals=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
               checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate([(originals[0],20),(originals[1],60),(originals[0],120)]):
        old=out/f"cam{i}-25.mov";nt=out/f"cam{i}-ntsc.mov"
        prep_video(src,old,first);nt_reel(old,nt);reels.append(nt)
    wavs=[out/"boom.wav",out/"radio.wav"];raw=[generate(p,k)for p,k in zip(wavs,[7,19])]
    expected_pcm=pcm(raw)
    sources={str(p):hashfile(p)for p in [*originals,*reels,*wavs]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    images={};counts={}
    for after,segments in [(False,INITIAL),(True,REANGLE)]:
        lab="reference-after"if after else"reference-before"
        with Kimo(exe=exe,timeout=240)as k:
            direct(k.call,reels,segments);images[lab]=frames(k.call,out,lab)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);protected=protect(c)
        ids=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*wavs]];c("pin_original_media",asset_ids=ids)
        before=snap(c,out,"pre-assembly")
        req=dict(record_in_frame=1,record_out_frame=19,
            cameras=[dict(role=role,asset_id=ids[i],record_in_frame=lo,record_out_frame=hi,source_in_frame=src)
                     for i,(role,(lo,hi,src))in enumerate(zip(["wide","side","reverse"],AVAILABLE))],
            sound=[dict(role=role,asset_id=ids[3+i],source_in_sample=src)for i,(role,src)in enumerate(zip(["boom","radio"],MIC_ORIGINS))],
            picture_segments=[dict(angle=i,record_in_frame=lo,record_out_frame=hi)for i,lo,hi in INITIAL])
        gap=json.loads(json.dumps(req));gap["picture_segments"][1]["record_in_frame"]=8
        refuse(c,"plan_native_multicam_assembly","contiguous",**gap)
        p=c("plan_native_multicam_assembly",**req)
        assert (p["record_in_sample"],p["record_out_sample"],p["sound_samples"])==(1602,30430,28828)
        assert len(p["fixed_audio_clips"])==2 and p["native_source_proof"]=="private_sha256_snapshot_v1"
        wrong=json.loads(json.dumps(req));wrong["sound"][0]["source_in_sample"]+=1
        refuse(c,"apply_native_multicam_assembly","stale",**wrong,expected_plan_sha256=p["plan_sha256"])
        old=wavs[0].read_bytes();st=wavs[0].stat();wavs[0].write_bytes(old[:-1]+bytes([old[-1]^1]));os.utime(wavs[0],ns=(st.st_atime_ns,st.st_mtime_ns))
        refuse(c,"apply_native_multicam_assembly","identity",**req,expected_plan_sha256=p["plan_sha256"])
        wavs[0].write_bytes(old);os.utime(wavs[0],ns=(st.st_atime_ns,st.st_mtime_ns))
        aplan=c("plan_native_multicam_assembly",**req);r=c("apply_native_multicam_assembly",**req,expected_plan_sha256=aplan["plan_sha256"]);g=r["multicam_id"];tr=r["track_id"]
        base=snap(c,out,"assembled");mic=fixed(base,g)
        assert base["kimo"]["schema_version"]==25 and base["editorial"]["multicams"][g]["native_audio_angles"]==[3,4]
        assert base["tracks"][0]==before["tracks"][0] and base["tracks"][0]["id"]==protected
        images["assembled"]=frames(c,out,"assembled","reference-before");counts["assembled"]=sound(c,out,"assembled",expected_pcm)
        c("undo");undone=snap(c,out,"assembly-undone");assert "multicams" not in undone["editorial"]or g not in undone["editorial"]["multicams"];assert undone["tracks"]==before["tracks"]
        c("redo");assert fixed(snap(c,out,"assembly-redone"),g)==mic
        q=dict(multicam_id=g,record_in_frame=6,record_out_frame=9,angle=1)
        refuse(c,"plan_multicam_picture_range","handles",multicam_id=g,record_in_frame=3,record_out_frame=7,angle=1)
        refuse(c,"switch_angle","plan_multicam_picture_range",multicam_id=g,t=t(7),angle=1)
        c("set_track",track_id=tr,locked=True);refuse(c,"plan_multicam_picture_range","locked",**q);c("set_track",track_id=tr,locked=False)
        p=c("plan_multicam_picture_range",**q);r=c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        assert len(r["fixed_audio_clips"])==2 and r["fixed_audio_unchanged"]
        after=snap(c,out,"reangled");assert fixed(after,g)==mic
        images["reangled"]=frames(c,out,"reangled","reference-after");counts["reangled"]=sound(c,out,"reangled",expected_pcm)
        c("undo");images["undo"]=frames(c,out,"undo","reference-before");counts["undo"]=sound(c,out,"undo",expected_pcm)
        c("redo");images["redo"]=frames(c,out,"redo","reference-after");counts["redo"]=sound(c,out,"redo",expected_pcm)
        snap(c,out,"incoming")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"incoming.kimo"))
        assert fixed(snap(c,out,"reloaded"),g)==mic
        images["reload"]=frames(c,out,"reload","reference-after");counts["reload"]=sound(c,out,"reload",expected_pcm)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"assembled.kimo"));marker=c("add_marker",time=t(11),name="Independent editor A anchor")["marker_id"]
        req=dict(base="file:"+str(out/"assembled.kimo"),theirs="file:"+str(out/"incoming.kimo"),merge_profile="verified_editorial",on_conflict="fail")
        p=c("project_merge",**req,dry_run=True);assert p["admissible"],p
        rr=c("project_merge",**req,expected_plan_sha256=p["plan_sha256"]);assert rr["changes"]==p["changes"]
        merged=snap(c,out,"merged");assert fixed(merged,g)==mic and merged["tracks"][0]==base["tracks"][0] and any(m["id"]==marker for m in merged["markers"])
        images["merged"]=frames(c,out,"merged","reference-after");counts["merged"]=sound(c,out,"merged",expected_pcm)
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=sources,
        complete_rgba_float32_comparisons=END*len(counts),compared_picture_bytes=END*len(counts)*W*H*16,
        exact_pcm16_codes=sum(counts.values()),exact_pcm16_codes_by_run=counts,complete_frame_hashes=images,
        camera_availability=AVAILABLE,initial_segments=INITIAL,reangle_segments=REANGLE,
        fixed_recorder_clip_ids=[v["id"]for v in mic],record_sample_span=[1602,30430],source_in_samples=MIC_ORIGINS,
        no_common_camera_overlap=True,fixed_recorder_strips_and_protected_tracks_unchanged=True,stale_gap_availability_lock_refusals=True,
        assembly_undo_redo_and_saved_project_merge=True,originals_unchanged=True,automatic_sync_claimed=False)
    proof["registered_native_vfr_cross_guard"]=cross_guard(exe,out)
    panel(out,proof);(out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({k:v for k,v in proof.items()if k!="complete_frame_hashes"}))

if __name__=="__main__":main()

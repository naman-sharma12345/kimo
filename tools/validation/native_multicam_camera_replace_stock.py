#!/usr/bin/env python3
"""Reviewed online camera version replacement on licensed silent CC0 originals.
The replacement is a lossless independently graded copy of camera A with nine
explicit leader frames; no fabricated camera geometry or inferred alignment.
Usage: python native_multicam_camera_replace_stock.py KIMO-MCP STOCK-DIR NEW-OUTPUT-DIR [--preview]
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import numpy as np
from PIL import Image, ImageDraw

from native_multicam_recorder_slip_stock import (
    END, FPS, H, W, Kimo, bwf, checked_original, hashfile, image, new,
    nt_reel, oracle, prep_video, protect, refuse, samp, snap, sound, t,
)
from native_multicam_record_resize_stock import pictures, segments

A, B = 4701, 9403
AVAIL = [(0,9,2),(2,8,5),(8,15,7)]
INITIAL = [(0,1,3),(1,3,6),(0,6,8),(2,8,13)]
ONLINE = [(3,1,3),(1,3,6),(3,6,8),(2,8,13)]
TOUCHED = [1,2,6,7]
CAPTURE = (1,4,6)


def raw_movie(path):
    data=subprocess.check_output(["ffmpeg","-nostdin","-v","error","-threads","1","-i",str(path),
        "-map","0:v:0","-an","-fps_mode","passthrough","-pix_fmt","rgb24","-threads:v","1","-f","rawvideo","pipe:1"])
    return np.frombuffer(data,dtype=np.uint8).reshape(-1,H,W,3)


def make_online(source,destination):
    raw=raw_movie(source)
    assert raw.shape==(32,H,W,3)
    # Explicit authored grade, NOT inferred IDT. Work within the same exact
    # tagged full-range RGB24 signal. Preserve the original native ordinals
    # after a nine-frame leader. Integer LUT is an independent pixel oracle.
    codes=raw.astype(np.int32)
    lifted=np.clip((codes*np.array([111,96,83],dtype=np.int32)+50)//100 + [8,3,-2],0,255).astype(np.uint8)
    # This editorial leader is never selected: its nine distinct slates make
    # an incorrect zero-origin or first-selected-cut mapping obvious.
    leader=np.zeros((9,H,W,3),np.uint8)
    for i in range(9):
        leader[i,:,:]=[31+17*i,17,7]
    expected=np.concatenate((leader,lifted))
    subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24",
        "-s",f"{W}x{H}","-r","30000/1001","-i","pipe:0","-an","-c:v","png","-threads:v","1",
        "-video_track_timescale","30000",str(destination)],input=expected.tobytes(),check=True)
    actual=raw_movie(destination);assert actual.tobytes()==expected.tobytes()
    return dict(source_ordinals=int(len(raw)),replacement_ordinals=int(len(actual)),leader_frames=9,
                exact_replacement_decoded_rgb_bytes=int(actual.nbytes),display_grade_changed_codes=int(np.count_nonzero(raw!=lifted)))


def direct(c,reels,rows):
    new(c);protect(c);track=c("add_track",name="Independent flat camera masters")["track_id"]
    ids=[c("import_media",path=str(p))["asset_id"]for p in reels]
    for i,a,b in rows:
        origin=(AVAIL[0][2]+9+a)if i==3 else (AVAIL[i][2]+a-AVAIL[i][0])
        clip=c("add_clip",track_id=track,source_type="media",asset_id=ids[i],start=t(a),duration=t(b-a),in_point=t(origin))["clip_id"]
        c("set_audio",clip_id=clip,mute=True)


def display(path):
    a=np.clip(image(path)[:,:,:3],0,1);rgb=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
    return Image.fromarray(np.uint8(np.round(rgb*255)))


def panel(out,proof):
    canvas=Image.new("RGB",(1034,725),"#111b28");d=ImageDraw.Draw(canvas)
    d.text((20,12),"KIMO / Online camera replacement",font_size=30,fill="white")
    d.text((20,53),"A graded source version with a nine-frame leader replaces both selected uses of camera A.",font_size=17,fill="#b3d1dd")
    d.text((20,95),"Original locked cut",font_size=18,fill="#c3e1eb");d.text((531,95),"New online camera master",font_size=18,fill="#c3e1eb")
    for row, f in enumerate((1,4,6)):
        y=122+192*row
        canvas.paste(display(out/f"assembled-{f:02d}.exr"),(20,y));canvas.paste(display(out/f"online-{f:02d}.exr"),(530,y))
        msg="CAM A / new look" if f in TOUCHED else "CAM B / untouched"
        d.text((350,y+15),f"Frame {f}",font_size=15,fill="white");d.text((350,y+44),msg,font_size=15,fill="#91e2cd")
        d.text((858,y+15),"Replaced only" if f in TOUCHED else "Bit-identical",font_size=15,fill="#b3d1dd")
        d.text((858,y+40),"source + anchor" if f in TOUCHED else "RGBA",font_size=15,fill="#b3d1dd")
    # Footer stays inside the last tile area only at its right edge; report
    # uses native pixel and original PCM oracle numbers, not visual similarity.
    d.text((858,585),f"{proof['exact_complete_f32_frames']} exact",font_size=17,fill="#91e2cd")
    d.text((858,608),"full frames",font_size=16,fill="#91e2cd")
    d.text((858,639),f"{proof['exact_pcm16_codes']:,}",font_size=17,fill="#91e2cd")
    d.text((858,662),"PCM16 codes",font_size=16,fill="#91e2cd")
    canvas.save(out/"native-multicam-camera-replace-stock.png")


def preview(out):
    width,height=1032,366
    dest=out/"native-multicam-camera-replace-preview.mp4"
    raw=bytearray()
    for f in range(END):
        tile=Image.new("RGB",(width,height),"#111b28");d=ImageDraw.Draw(tile)
        d.text((20,10),"KIMO / Replace the camera master, keep the edit",font_size=29,fill="white")
        d.text((20,52),f"Record frame {f:02d}   |   Slowed native 29.97 fps stock frames at 4 fps for inspection",font_size=16,fill="#b5d3df")
        for x,label,title in [(20,"assembled","Original source master"),(540,"online","Replacement graded master")]:
            tile.paste(display(out/f"{label}-{f:02d}.exr"),(x,83))
            d.text((x,272),title,font_size=17,fill="white")
            for i,lo,hi in INITIAL:
                d.rectangle((x+lo*22,310,x+hi*22-1,329),fill=["#3a8483","#a7774f","#6375a4"][i])
            d.line((x+f*22+11,305,x+f*22+11,337),fill="white",width=2)
        d.text((355,139),"CAM A replaced" if f in TOUCHED else "Unchanged",font_size=18,fill="#90e2cc")
        d.text((20,343),"Actual FLOAT32 native renders; silent display preview. Original cuts and audio timing stay fixed.",font_size=14,fill="#b5d3df")
        raw.extend(tile.tobytes())
    subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s",f"{width}x{height}","-r","4","-i","pipe:0","-an","-c:v","libx264","-threads:v","1","-crf","17","-pix_fmt","yuv420p","-movflags","+faststart",str(dest)],input=raw,check=True)
    meta=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames","-show_entries","stream=codec_type,nb_read_frames,width,height:format=duration","-of","json",str(dest)]))
    assert len(meta["streams"])==1;v=meta["streams"][0]
    assert v["codec_type"]=="video" and int(v["nb_read_frames"])==END and abs(float(meta["format"]["duration"])-END/4)<.001
    return dict(filename=dest.name,sha256=hashfile(dest),duration_seconds=END/4,actual_native_frame_pairs=END,audio=False)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for x in ["binary","stock","output"]:p.add_argument(x,type=Path)
    p.add_argument("--preview",action="store_true");a=p.parse_args()
    out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,k)in enumerate([(orig[0],20),(orig[1],60),(orig[0],120)]):
        tmp=out/f"cam{i}-25.mov";nt=out/f"cam{i}-ntsc.mov";prep_video(src,tmp,k);nt_reel(tmp,nt);reels.append(nt)
    replacement=out/"wide-graded-online.mov";grade=make_online(reels[0],replacement);reels.append(replacement)
    wavs=[out/"boom48.wav",out/"radio96.wav"]
    raw=[bwf(wavs[0],48000,7,"BOOM"),bwf(wavs[1],96000,19,"RADIO")]
    want=oracle(*raw,A,B)[0]
    sources={str(p):hashfile(p)for p in [*orig,*reels,*wavs]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    states={};audio={}
    def compare(c,label,reference):
        keep=range(END) if a.preview and label in ("assembled","online") else CAPTURE if label in ("assembled","online")else ()
        states[label]=pictures(c,out,label,reference,keep);audio[label]=sound(c,out,label,want)
    for label,cuts in [("flat-original",INITIAL),("flat-online",ONLINE)]:
        with Kimo(exe=exe,timeout=240)as k:direct(k.call,reels,cuts);pictures(k.call,out,label)
    plan="plan_multicam_camera_replace";apply="apply_multicam_camera_replace"
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);protect(c);ids=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*wavs]]
        c("pin_original_media",asset_ids=ids)
        req=dict(record_in_frame=1,record_out_frame=13,cameras=[
            dict(role=r,asset_id=ids[i],record_in_frame=lo,record_out_frame=hi,source_in_frame=src)
            for i,(r,(lo,hi,src))in enumerate(zip(["wide","side","reverse"],AVAIL))],
            sound=[dict(role=r,asset_id=ids[4+i],source_in_sample=src,source_clock="native_wave",source_rate_hz=rate)
            for i,(r,src,rate)in enumerate([("boom",A,48000),("radio",B,96000)])],picture_segments=segments(INITIAL))
        q=c("plan_native_multicam_assembly",**req);assembled=c("apply_native_multicam_assembly",**req,expected_plan_sha256=q["plan_sha256"])
        gid=assembled["multicam_id"];tr=assembled["track_id"];base=snap(c,out,"assembled")
        compare(c,"assembled","flat-original")
        q=dict(multicam_id=gid,camera_recipe_clip_id=assembled["camera_availability"][0]["recipe_clip_id"],replacement_asset_id=ids[3],replacement_source_in_frame=11)
        def review():return c(plan,**q)
        refuse(c,plan,"complete retained camera availability",**(q|{"replacement_source_in_frame":33}))
        refuse(c,plan,"stable managed picture camera recipe",**(q|{"camera_recipe_clip_id":assembled["picture_segments"][0]["clip_id"]}))
        c("set_track",track_id=tr,locked=True);refuse(c,plan,"locked",**q);c("set_track",track_id=tr,locked=False)
        r=review();assert len(r["selected_live_cuts"])==2
        refuse(c,apply,"stale",**(q|{"replacement_source_in_frame":10}),expected_plan_sha256=r["plan_sha256"])
        for path in [reels[0],replacement]:
            stat=path.stat();data=path.read_bytes()
            try:
                path.write_bytes(data[:-1]+bytes([data[-1]^1]));os.utime(path,ns=(stat.st_atime_ns,stat.st_mtime_ns))
                refuse(c,apply,"identity",**q,expected_plan_sha256=r["plan_sha256"])
            finally:
                path.write_bytes(data);os.utime(path,ns=(stat.st_atime_ns,stat.st_mtime_ns))
        reply=c(apply,**q,expected_plan_sha256=r["plan_sha256"]);assert reply["fixed_audio_unchanged"]and reply["other_clips_unchanged"]
        online=snap(c,out,"online");compare(c,"online","flat-online")
        assert online["kimo"]["schema_version"]==base["kimo"]["schema_version"]==26
        g0=base["editorial"]["multicams"][gid];g1=online["editorial"]["multicams"][gid]
        assert g1["switches"]==g0["switches"]and g1["generated_ids"]==g0["generated_ids"]and g1["angles"][1:]==g0["angles"][1:]
        assert online["tracks"][0]==base["tracks"][0] and online["tracks"][-1]["clips"][4:]==base["tracks"][-1]["clips"][4:]
        c("undo");compare(c,"undo","flat-original");c("redo");compare(c,"redo","flat-online")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"online.kimo"));compare(c,"reopened","flat-online")
        c("load_project",path=str(out/"assembled.kimo"))
        m=c("project_merge",base="file:"+str(out/"assembled.kimo"),theirs="file:"+str(out/"online.kimo"),merge_profile="verified_editorial",on_conflict="fail",dry_run=True)
        assert not m["admissible"] and "fixed audio recipe" in m["blocker"]
        trim=dict(multicam_id=gid,record_in_frame=9,record_out_frame=12,head_segments=[],tail_segments=[])
        r=c("plan_multicam_record_resize",**trim);c("apply_multicam_record_resize",**trim,expected_plan_sha256=r["plan_sha256"])
        b=snap(c,out,"before-inactive-online")
        r=c(plan,**q);assert r["selected_live_cuts"]==[]
        c(apply,**q,expected_plan_sha256=r["plan_sha256"]);after=snap(c,out,"inactive-online")
        assert after["tracks"]==b["tracks"] and after["kimo"]["schema_version"]==27
        c("load_project",path=str(out/"inactive-online.kimo"))
        restore=dict(multicam_id=gid,record_in_frame=1,record_out_frame=13,head_segments=segments(INITIAL[:3]+[(2,8,9)]),tail_segments=segments([(2,12,13)]))
        p=c("plan_multicam_record_resize",**restore);c("apply_multicam_record_resize",**restore,expected_plan_sha256=p["plan_sha256"]);compare(c,"restored","flat-online")
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    assert [i for i,(x,y)in enumerate(zip(states["assembled"],states["online"]))if x!=y]==TOUCHED
    assert all(v["float32_bit_mismatches"]==0 for v in audio.values())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=sources,grade_source_proof=grade,fps=FPS,
       exact_complete_f32_frames=END*len(states),complete_picture_bytes=END*len(states)*W*H*16,
       exact_pcm16_codes=sum(x["pcm16_codes"]for x in audio.values()),float32_max_abs=max(x["float32_max_abs"]for x in audio.values()),
       float32_bit_mismatches=sum(x["float32_bit_mismatches"]for x in audio.values()),complete_f32_rgba_hashes=states,
       changed_record_frames=TOUCHED,other_record_frames_bit_identical=True,camera_availability=[0,9],native_source_anchor_before=2,native_source_anchor_after=11,
       all_fixed_audio_bit_identical=True,originals_unchanged=True,inactive_replacement_restores_new_source=True,stale_lock_hidden_handle_dual_source_and_merge_refused=True,
       source_credit="Mount Hood (Pastelitodepapa) and speedboat (bellergy), CC0; independently generated nonmusical technical recorder PCM")
    panel(out,proof)
    if a.preview:proof["preview"]=preview(out)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({k:v for k,v in proof.items()if k!="complete_f32_rgba_hashes"}))


if __name__=="__main__":main()

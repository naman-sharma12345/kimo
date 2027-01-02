#!/usr/bin/env python3
"""Exact scene permutation of live managed reels and linked J/L strips.
See docs/editorial/section-permutation.md.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image, ImageDraw
from linked_range_extract_stock import audio as add_audio, picture
from linked_sound_roll_stock import generate
from native_multicam_camera_replace_stock import display
from native_multicam_extract_stock import layer, track, linked_picture, graphic
from native_multicam_record_resize_stock import pictures
from native_multicam_recorder_slip_stock import (
    FPS,H,W,Kimo,bwf,checked_original,hashfile,new,nt_reel,prep_video,refuse,samp,snap,sound,t,
)
END=30
N=(END*1001*48000+29999)//30000
ORDER=[(0,10),(20,25),(10,20),(25,30)]
REELS=[
    (12,23,[(11,17,2),(15,22,5),(20,26,7)],[(0,12,16),(1,16,21),(2,21,23)],4701,9403),
    (23,25,[(21,28,2),(22,28,4),(23,29,7)],[(0,23,24),(2,24,25)],2101,5401),
]
# Source ordinals authored independently; never use a Kimo permutation result.
BASE=[(0,12,16,3),(1,16,21,6),(2,21,23,8),(0,23,24,4),(2,24,25,8)]
PERM=[(1,10,11,10),(2,11,13,8),(0,13,14,4),(2,14,15,8),(0,17,21,3),(1,21,25,6)]
ANGLE=[(2,10,11,7),*PERM[1:]]
LINKED=[(11,24,2)]
LINKED_PERM=[(16,25,2),(10,14,11)]
GRAPH=[(11,24)]
GRAPH_PERM=[(16,25),(10,14)]
PLAN,APPLY="plan_sync_section_permutation","apply_sync_section_permutation"


def slate(c):
    tr=track(c,"Protected final slate")
    layer(c,tr,29,30,[.2,.3,.4])
    c("set_track",track_id=tr,locked=True)
    return tr


def foreground(c):
    tr=track(c,"Protected translucent foreground")
    layer(c,tr,0,END,[.1,.3,.2],.1)
    c("set_track",track_id=tr,locked=True)
    return tr


def flat(c,reels,rows,after):
    new(c);slate(c)
    ids=[c("import_media",path=str(p))["asset_id"]for p in reels]
    tr=track(c,"Independent original flat master")
    for i,lo,hi,src in rows:picture(c,tr,ids[i],lo,hi,src)
    linked_picture(c,track(c,"Independent original B-camera"),ids[2],LINKED_PERM if after else LINKED)
    graphic(c,track(c,"Independent selected graphic"),GRAPH_PERM if after else GRAPH)
    foreground(c)


def expected_audio(raw,external):
    # Actual original source words + independent 257-tap f64 Kaiser-sinc
    # recorder reference; no Kimo samples or timing receipts used.
    boom,radio=raw
    original=np.zeros((2,N),dtype="<f4")
    offset=np.arange(-128,129,dtype=np.float64)
    h=2*(22500/96000)*np.sinc(2*(22500/96000)*offset)*np.i0(10.5*np.sqrt(np.maximum(0,1-(offset/128)**2)))/np.i0(10.5)
    h/=h.sum()
    windows=np.lib.stride_tricks.sliding_window_view(radio*np.sqrt(.5),257)
    for lo,hi,_,_,bo,ra in REELS:
        a,b=samp(lo),samp(hi)
        mic48=(boom[bo:bo+b-a]*np.sqrt(.5)).astype("<f4")
        centers=ra+2*np.arange(b-a)
        assert centers.min()>=128 and centers.max()+128<len(radio)
        mic96=(windows[centers-128]@h).astype("<f4")
        original[:,a:b]+=mic48
        original[:,a:b]+=mic96
    for pcm,lead,tail,origin in [(external[0],31,0,7001),(external[1],0,47,7601)]:
        a,b=samp(11)-lead,samp(24)+tail
        original[:,a:b]+=pcm[origin:origin+b-a].T.astype("<f4")/32768
    permuted=np.concatenate([original[:,samp(a):samp(b)]for a,b in ORDER],axis=1)
    assert original.shape==permuted.shape and np.max(np.abs(original))<.5
    return original,permuted


def visuals(out,proof,preview):
    width=1032
    views=[("original","Original cut",BASE),("permuted","Scene B before scene A",PERM),("reangled","New live camera angle",ANGLE)]
    def row(im,d,f,y):
        for j,(label,title,rows) in enumerate(views):
            x=15+j*336;d.text((x,y),title,font_size=17,fill="white")
            im.paste(display(out/f"{label}-{f:02d}.exr"),(x,y+25))
            d.text((x,y+209),f"Record frame {f:02d}",font_size=15,fill="#b5cbdc")
            for i,a,b,_ in rows:d.rectangle((x+a*10,y+236,x+b*10-1,y+251),fill=["#438b85","#b47d50","#6968aa"][i])
            d.line((x+f*10+5,y+231,x+f*10+5,y+256),fill="white",width=2)
    panel=Image.new("RGB",(width,695),"#111b28");d=ImageDraw.Draw(panel)
    d.text((15,12),"KIMO / Reorder complete scenes, keep all reels live",font_size=27,fill="white")
    d.text((15,50),"Unequal 10- and 5-frame scenes swap; linked picture, audio, graphics and scene notes follow.",font_size=16,fill="#b5cbdc")
    for n,f in enumerate((10,21)):row(panel,d,f,88+275*n)
    d.text((15,659),f"Exact +5 / -10 frame shifts | {proof['complete_f32_frames']} F32 frames | {proof['exact_pcm16_codes']:,} PCM16 codes",font_size=21,fill="#8ce0c3")
    panel.save(out/"native-section-permutation-stock.png")
    if preview:
        dest=out/"native-section-permutation-preview.mp4";raw=bytearray()
        for f in range(END):
            im=Image.new("RGB",(width,348),"#111b28");d=ImageDraw.Draw(im)
            d.text((15,12),"KIMO / Move the scene, retain the edit",font_size=24,fill="white")
            row(im,d,f,49)
            d.text((15,320),"Actual native 29.97 fps frames, slowed to 4 fps; silent display-only review.",font_size=15,fill="#b5cbdc");raw.extend(im.tobytes())
        subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s",f"{width}x348","-r","4","-i","pipe:0","-an",
            "-c:v","libx264","-threads:v","1","-crf","17","-pix_fmt","yuv420p","-movflags","+faststart",str(dest)],input=raw,check=True)
        p=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames","-show_entries","stream=codec_type,nb_read_frames:format=duration","-of","json",str(dest)]))
        assert len(p["streams"])==1 and p["streams"][0]["codec_type"]=="video"
        assert int(p["streams"][0]["nb_read_frames"])==END and abs(float(p["format"]["duration"])-END/4)<.001
        proof["preview"]=dict(filename=dest.name,sha256=hashfile(dest),duration_seconds=END/4,audio=False)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for key in ("binary","stock","output"):p.add_argument(key,type=Path)
    p.add_argument("--preview",action="store_true")
    args=p.parse_args();out=args.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(args.stock.resolve(),"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(args.stock.resolve(),"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate([(orig[0],20),(orig[1],60),(orig[0],120)]):
        tmp,r=out/f"cam{i}-25.mov",out/f"cam{i}-ntsc.mov";prep_video(src,tmp,first);nt_reel(tmp,r);reels.append(r)
    audio=[out/f for f in ("boom48.wav","radio96.wav","j48.wav","l48.wav")]
    raw=[bwf(audio[0],48000,7,"BOOM"),bwf(audio[1],96000,19,"RADIO")]
    external=[generate(audio[2],37),generate(audio[3],43)]
    expected=expected_audio(raw,external)
    sources={str(q):hashfile(q)for q in [*orig,*reels,*audio]}
    exe=str(args.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    frames,mixes={},{}
    def check(c,label,ref):
        visible=label in ("original","permuted","reangled")
        keep=range(END)if args.preview and visible else (10,21)if visible else ()
        frames[label]=pictures(c,out,label,ref,keep,end_frame=END)
        mixes[label]=sound(c,out,label,expected[ref!="flat-base"],sample_count=N)
    for label,rows in [("flat-base",BASE),("flat-perm",PERM),("flat-angle",ANGLE)]:
        with Kimo(exe=exe,timeout=240)as k:
            flat(k.call,reels,rows,label!="flat-base");pictures(k.call,out,label,end_frame=END)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);fixed=slate(c)
        ids=[c("import_media",path=str(q))["asset_id"]for q in [*reels,*audio]]
        c("pin_original_media",asset_ids=ids)
        def pair(plan,apply,q):
            p=c(plan,**q);return c(apply,**q,expected_plan_sha256=p["plan_sha256"])
        assembled=[]
        for lo,hi,avail,cuts,bo,ra in REELS:
            q=dict(record_in_frame=lo,record_out_frame=hi,cameras=[dict(role=r,asset_id=ids[i],record_in_frame=a,record_out_frame=b,source_in_frame=src)
                for i,(r,(a,b,src))in enumerate(zip(("wide","side","reverse"),avail))],
                sound=[dict(role=r,asset_id=ids[3+i],source_in_sample=o,source_clock="native_wave",source_rate_hz=hz)
                for i,(r,o,hz)in enumerate([("boom",bo,48000),("radio",ra,96000)])],
                picture_segments=[dict(angle=i,record_in_frame=a,record_out_frame=b)for i,a,b in cuts])
            assembled.append(pair("plan_native_multicam_assembly","apply_native_multicam_assembly",q))
        v=track(c,"Linked B-camera");clip,=linked_picture(c,v,ids[2],LINKED)
        mts=[];mics=[]
        for i,lead,tail,src in [(5,31,0,7001),(6,0,47,7601)]:
            tr=track(c,f"Linked recorder {i}");mts.append(tr);mics.append(add_audio(c,tr,ids[i],samp(11)-lead,samp(24)+tail,src))
        c("link_av_clips",picture_clip_id=clip,audio_clip_ids=mics)
        gr=track(c,"Selected graphic");graphic(c,gr,GRAPH)
        fg=foreground(c)
        c("add_marker",time=t(12),duration=t(2),name="Contained scene note")
        c("add_marker",time=t(22),name="Action")
        a,b=[x["track_id"]for x in assembled]
        req=dict(ranges=ORDER,track_ids=[a,b,v,*mts,gr],marker_mode="permute",managed_multicam_overlap_track_ids=[v,*mts,gr,fg])
        before=snap(c,out,"original");check(c,"original","flat-base")
        def blocked(q,why):
            p=c(PLAN,**q);assert not p["admissible"]and why in p["blocker"],p
            refuse(c,APPLY,why,**q,expected_plan_sha256=p["plan_sha256"])
        blocked(req|{"ranges":[[0,10],[21,25],[10,21],[25,30]]},"common picture/48 kHz sample lattice")
        blocked(req|{"ranges":[[0,10],[20,25],[10,15],[25,30]]},"partition")
        blocked(req|{"ranges":[[0,11],[21,26],[11,21],[26,30]]},"orphan linked J/L")
        blocked(req|{"ranges":[[0,5],[20,25],[5,20],[25,30]]},"retained camera/recorder availability")
        blocked(req|{"track_ids":[a,b,v,mts[0],gr]},"explicit sync track scope")
        blocked(req|{"track_ids":[a,v,*mts,gr]},"unselected managed reel")
        blocked(req|{"managed_multicam_overlap_track_ids":[]},"ordinary overlap authorization")
        p=c(PLAN,**req);assert p["admissible"],p
        refuse(c,APPLY,"stale",**(req|{"marker_mode":"preserve"}),expected_plan_sha256=p["plan_sha256"])
        for path in (reels[0],audio[1]):
            st,data=path.stat(),path.read_bytes()
            try:
                path.write_bytes(data[:-1]+bytes([data[-1]^1]));os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
                refuse(c,APPLY,"identity",**req,expected_plan_sha256=p["plan_sha256"])
            finally:path.write_bytes(data);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert snap(c,out,"after-refusals")==before
        r=c(APPLY,**req,expected_plan_sha256=p["plan_sha256"])
        assert r["applied"]and r["changes"]==p["changes"]
        changes=r["changes"];groups=changes["managed_reels"];right=groups[0]["surviving_reels"][1]
        gid=right["multicam_id"]
        assert (right["record_in_frame"],right["record_out_frame"])==(10,13)
        assert right["fixed_audio_clips"][1]["native_source_in_sample"]==9403+2*(samp(20)-samp(12))
        assert [(x["record_in_frame"],x["record_out_frame"],x["source_in_frame"])for x in right["camera_availability"]]==[(x-10,y-10,z)for x,y,z in REELS[0][2]]
        assert [x["new_record_in"]for x in changes["markers"]]==[17,12]
        after=snap(c,out,"permuted")
        assert len(after["editorial"]["multicams"])==3 and len(after["editorial"]["av_links"])==2
        for tr in (fixed,fg):assert next(x for x in before["tracks"]if x["id"]==tr)==next(x for x in after["tracks"]if x["id"]==tr)
        check(c,"permuted","flat-perm")
        c("undo");check(c,"undo","flat-base")
        c("redo");check(c,"redo","flat-perm")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"permuted.kimo"));check(c,"reopened","flat-perm")
        q=dict(multicam_id=gid,record_in_frame=10,record_out_frame=11,angle=2)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        check(c,"reangled","flat-angle")
    assert frames["original"]==frames["undo"]and frames["permuted"]==frames["redo"]==frames["reopened"]
    assert [i for i,(x,y)in enumerate(zip(frames["permuted"],frames["reangled"]))if x!=y]==[10]
    assert all(x["float32_bit_mismatches"]==0 for x in mixes.values())
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_sha256=sources,fps=FPS,program_frames=END,
        original_frame_ranges_in_output_order=ORDER,complete_f32_frames=len(frames)*END,complete_f32_picture_bytes=len(frames)*END*W*H*16,
        exact_pcm16_codes=sum(x["pcm16_codes"]for x in mixes.values()),float32_bit_mismatches=sum(x["float32_bit_mismatches"]for x in mixes.values()),
        managed_reels=groups,scene_markers=changes["markers"],complete_rgba_hashes=frames,
        linked_jl=True,complete_camera_availability=True,unselected_tracks_unchanged=True,original_hashes_unchanged=True,
        credit="Mount Hood by Pastelitodepapa and speedboat by bellergy (CC0); generated nonmusical technical PCM.")
    visuals(out,proof,args.preview)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items()if k!="complete_rgba_hashes"}))


if __name__=="__main__":main()

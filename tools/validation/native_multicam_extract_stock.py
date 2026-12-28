#!/usr/bin/env python3
"""Live two-reel studio sequence ripple extract, mixed linked/native PCM.
See docs/editorial/multicam-extract.md for contract and source provenance.
"""
import argparse
import json
import os
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw
from linked_range_extract_stock import audio as add_audio, picture
from linked_sound_roll_stock import generate
from native_multicam_camera_replace_stock import display
from native_multicam_record_resize_stock import pictures
from native_multicam_recorder_slip_stock import (
    FPS,H,W,Kimo,bwf,checked_original,hashfile,new,nt_reel,prep_video,refuse,samp,snap,sound,t,
)

END=27
N=(END*1001*48000+29999)//30000
START,STOP=8,13
SHIFT=samp(STOP)-samp(START)
REELS=[
    (6,18,[(5,11,2),(8,16,5),(13,21,7)],[(0,6,10),(1,10,15),(2,15,18)],4701,9403),
    (18,23,[(17,24,2),(18,25,4),(21,26,7)],[(0,18,20),(1,20,21),(2,21,23)],2101,5401),
]
# Explicit independent record/source mappings, not derived from a Kimo plan.
BASE=[(0,6,10,3),(1,10,15,7),(2,15,18,9),(0,18,20,3),(1,20,21,6),(2,21,23,7)]
CUT=[(0,6,8,3),(1,8,10,10),(2,10,13,9),(0,13,15,3),(1,15,16,6),(2,16,18,7)]
ANGLE=[CUT[0],(2,8,9,7),(1,9,10,11),*CUT[2:]]
LINKED=[(7,20,2)]
LINKED_CUT=[(7,8,2),(8,15,8)]
GRAPH=[(7,19)]
GRAPH_CUT=[(7,8),(8,14)]
PLAN,APPLY="plan_linked_range_extract","apply_linked_range_extract"


def layer(c,track,a,b,rgb,opacity=1.):
    clip=c("add_clip",track_id=track,source_type="solid",start=t(a),duration=t(b-a),color=rgb)["clip_id"]
    if opacity!=1.:c("set_property",clip_id=clip,property="opacity",value=opacity)
    return clip


def track(c,name):
    return c("add_track",name=name)["track_id"]


def protected_slate(c):
    tr=track(c,"Protected record slate")
    layer(c,tr,26,27,[.3,.4,.5])
    c("set_track",track_id=tr,locked=True)
    return tr


def locked_foreground(c):
    tr=track(c,"Protected translucent foreground")
    layer(c,tr,0,END,[.1,.3,.2],.1)
    c("set_track",track_id=tr,locked=True)
    return tr


def linked_picture(c,tr,asset,rows):
    clips=[]
    for lo,hi,src in rows:
        clip=picture(c,tr,asset,lo,hi,src)
        c("set_property",clip_id=clip,property="opacity",value=.18)
        clips.append(clip)
    return clips


def graphic(c,tr,rows):
    for lo,hi in rows:layer(c,tr,lo,hi,[.2,.1,.3],.15)


def flat(c,reels,rows,after):
    new(c)
    protected_slate(c)
    ids=[c("import_media",path=str(p))["asset_id"]for p in reels]
    tr=track(c,"Flat original-only picture")
    for i,lo,hi,src in rows:picture(c,tr,ids[i],lo,hi,src)
    linked_picture(c,track(c,"Ordinary original-only B-camera"),ids[2],LINKED_CUT if after else LINKED)
    graphic(c,track(c,"Ordinary original-only lower-third"),GRAPH_CUT if after else GRAPH)
    locked_foreground(c)


def native_audio(raw):
    boom,radio=raw
    mixed=np.zeros((2,N),dtype="<f4")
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
        mixed[:,a:b]+=mic48
        mixed[:,a:b]+=mic96
    return mixed


def expected_audio(raw,external):
    # Separate source-word oracle, ordered in the tracks' actual draw/mix
    # order, never a Kimo readback or timing report.
    mixed=native_audio(raw)
    for pcm,lead,tail,origin in [(external[0],31,0,7001),(external[1],0,47,7601)]:
        lo,hi=samp(7)-lead,samp(20)+tail
        mixed[:,lo:hi]+=pcm[origin:origin+hi-lo].T.astype("<f4")/32768
    after=np.zeros_like(mixed)
    after[:,:samp(START)]=mixed[:,:samp(START)]
    after[:,samp(START):N-SHIFT]=mixed[:,samp(STOP):]
    assert np.max(np.abs(mixed))<.5
    return mixed,after


def visuals(out,proof,preview):
    width=1032
    views=[("original","Before extract",BASE),("extracted","After removing [8,13)",CUT),("reangled","Live re-angle after splice",ANGLE)]
    def row(canvas,d,frame,y):
        for j,(label,title,rows) in enumerate(views):
            x=15+j*336
            d.text((x,y),title,font_size=15,fill="white")
            canvas.paste(display(out/f"{label}-{frame:02d}.exr"),(x,y+24))
            d.text((x,y+208),f"Record frame {frame:02d}",font_size=15,fill="#b5cbdc")
            for i,lo,hi,_ in rows:d.rectangle((x+lo*11,y+235,x+hi*11-1,y+250),fill=["#438b85","#b47d50","#6968aa"][i])
            d.line((x+frame*11+5,y+230,x+frame*11+5,y+255),fill="white",width=2)
            if j==0:d.rectangle((x+8*11,y+231,x+13*11,y+254),outline="#efb56c",width=2)
    panel=Image.new("RGB",(width,680),"#111b28");d=ImageDraw.Draw(panel)
    d.text((15,12),"KIMO / Whole-sequence ripple extract, multicam still editable",font_size=25,fill="white")
    d.text((15,50),"Actual CC0 stock beneath a linked second camera, selected graphic and unchanged locked overlay.",font_size=16,fill="#b5cbdc")
    for n,frame in enumerate((8,15)):row(panel,d,frame,86+270*n)
    d.text((15,641),f"5 frames / 8,008 samples removed atomically  |  {proof['complete_f32_frames']} exact frames  |  {proof['exact_pcm16_codes']:,} PCM16 codes",font_size=18,fill="#8ce0c3")
    panel.save(out/"native-multicam-extract-stock.png")
    if preview:
        dest=out/"native-multicam-extract-preview.mp4"
        raw=bytearray()
        for frame in range(END):
            im=Image.new("RGB",(width,348),"#111b28");d=ImageDraw.Draw(im)
            d.text((15,12),"KIMO / Re-cut a whole sequence without flattening its live reels",font_size=24,fill="white")
            row(im,d,frame,49)
            d.text((15,320),"Actual native 29.97 fps frames, slowed to 4 fps for silent review.",font_size=15,fill="#b5cbdc")
            raw.extend(im.tobytes())
        subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s",f"{width}x348",
            "-r","4","-i","pipe:0","-an","-c:v","libx264","-threads:v","1","-crf","17","-pix_fmt","yuv420p","-movflags","+faststart",str(dest)],input=raw,check=True)
        p=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames","-show_entries","stream=codec_type,nb_read_frames:format=duration","-of","json",str(dest)]))
        assert len(p["streams"])==1 and p["streams"][0]["codec_type"]=="video"
        assert int(p["streams"][0]["nb_read_frames"])==END and abs(float(p["format"]["duration"])-END/4)<.001
        proof["preview"]=dict(filename=dest.name,sha256=hashfile(dest),duration_seconds=END/4,audio=False)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for k in ("binary","stock","output"):parser.add_argument(k,type=Path)
    parser.add_argument("--preview",action="store_true")
    args=parser.parse_args()
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=False)
    originals=[checked_original(args.stock.resolve(),"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
               checked_original(args.stock.resolve(),"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first) in enumerate([(originals[0],20),(originals[1],60),(originals[0],120)]):
        tmp,p=out/f"cam{i}-25.mov",out/f"cam{i}-ntsc.mov";prep_video(src,tmp,first);nt_reel(tmp,p);reels.append(p)
    audio=[out/f for f in ("boom48.wav","radio96.wav","j48.wav","l48.wav")]
    raw=[bwf(audio[0],48000,7,"BOOM"),bwf(audio[1],96000,19,"RADIO")]
    external=[generate(audio[2],37),generate(audio[3],43)]
    expected=expected_audio(raw,external)
    sources={str(p):hashfile(p)for p in [*originals,*reels,*audio]}
    exe=str(args.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    frames,mixes={},{}
    def check(c,label,ref):
        is_visible=label in ("original","extracted","reangled")
        keep=range(END) if args.preview and is_visible else (8,15) if is_visible else ()
        frames[label]=pictures(c,out,label,ref,keep,end_frame=END)
        mixes[label]=sound(c,out,label,expected[ref!="flat-base"],sample_count=N)
    for label,rows in [("flat-base",BASE),("flat-cut",CUT),("flat-angle",ANGLE)]:
        with Kimo(exe=exe,timeout=240)as k:
            flat(k.call,reels,rows,label!="flat-base");pictures(k.call,out,label,end_frame=END)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);slate=protected_slate(c)
        ids=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*audio]]
        c("pin_original_media",asset_ids=ids)
        def pair(plan,apply,req):
            p=c(plan,**req)
            return c(apply,**req,expected_plan_sha256=p["plan_sha256"])
        assembled=[]
        for lo,hi,avail,cuts,bo,ra in REELS:
            q=dict(record_in_frame=lo,record_out_frame=hi,
                cameras=[dict(role=r,asset_id=ids[i],record_in_frame=a,record_out_frame=b,source_in_frame=src)
                    for i,(r,(a,b,src))in enumerate(zip(("wide","side","reverse"),avail))],
                sound=[dict(role=r,asset_id=ids[3+i],source_in_sample=origin,source_clock="native_wave",source_rate_hz=rate)
                    for i,(r,origin,rate)in enumerate([("boom",bo,48000),("radio",ra,96000)])],
                picture_segments=[dict(angle=i,record_in_frame=a,record_out_frame=b)for i,a,b in cuts])
            assembled.append(pair("plan_native_multicam_assembly","apply_native_multicam_assembly",q))
        v=track(c,"Linked original B-camera")
        clip,=linked_picture(c,v,ids[2],LINKED)
        mtracks=[];microphones=[]
        for i,lead,tail,origin in [(5,31,0,7001),(6,0,47,7601)]:
            tr=track(c,f"Linked original recorder {i}");mtracks.append(tr)
            microphones.append(add_audio(c,tr,ids[i],samp(7)-lead,samp(20)+tail,origin))
        c("link_av_clips",picture_clip_id=clip,audio_clip_ids=microphones)
        gr=track(c,"Selected graphic");graphic(c,gr,GRAPH)
        locked=locked_foreground(c)
        first,second=[x["track_id"]for x in assembled]
        q=dict(start_frame=START,end_frame=STOP,boundary_mode="split",marker_mode="preserve",
            track_ids=[first,second,v,*mtracks,gr],managed_multicam_overlap_track_ids=[v,*mtracks,gr,locked])
        before=snap(c,out,"original");check(c,"original","flat-base")
        def blocked(request,why):
            p=c(PLAN,**request);assert not p["admissible"]and why in p["blocker"],p
            refuse(c,APPLY,why,**request,expected_plan_sha256=p["plan_sha256"])
        blocked(q|{"end_frame":12},"integral 48 kHz sample displacement")
        blocked(q|{"track_ids":[first,second,v,mtracks[0],gr]},"explicit sync track scope")
        blocked(q|{"track_ids":[second]},"collides with another managed reel")
        blocked(q|{"managed_multicam_overlap_track_ids":[]},"ordinary overlap authorization")
        p=c(PLAN,**q);assert p["admissible"],p
        assert p["removed_samples"]==SHIFT==8008
        refuse(c,APPLY,"stale",**(q|{"marker_mode":"ripple"}),expected_plan_sha256=p["plan_sha256"])
        for path in (reels[0],audio[1]):
            st,b=path.stat(),path.read_bytes()
            try:
                path.write_bytes(b[:-1]+bytes([b[-1]^1]));os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
                refuse(c,APPLY,"identity",**q,expected_plan_sha256=p["plan_sha256"])
            finally:path.write_bytes(b);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert snap(c,out,"after-refusals")==before
        r=c(APPLY,**q,expected_plan_sha256=p["plan_sha256"])
        assert r["applied"]and r["changes"]==p["changes"]
        rows=r["changes"]["managed_multicam_reels"]
        assert len(rows)==2 and len(rows[0]["surviving_reels"])==2 and len(rows[1]["surviving_reels"])==1
        right=rows[0]["surviving_reels"][1]
        gid=right["multicam_id"]
        assert (right["record_in_frame"],right["record_out_frame"])==(8,13)
        assert right["fixed_audio_clips"][1]["native_source_in_sample"]==9403+2*(samp(13)-samp(6))
        assert [(x["record_in_frame"],x["record_out_frame"],x["source_in_frame"])for x in right["camera_availability"]]==[(a-5,b-5,s)for a,b,s in REELS[0][2]]
        after=snap(c,out,"extracted")
        assert len(after["editorial"]["multicams"])==3 and len(after["editorial"]["av_links"])==2
        for tr in (slate,locked):
            assert next(t for t in before["tracks"]if t["id"]==tr)==next(t for t in after["tracks"]if t["id"]==tr)
        check(c,"extracted","flat-cut")
        c("undo");check(c,"undo","flat-base")
        c("redo");check(c,"redo","flat-cut")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"extracted.kimo"));check(c,"reopened","flat-cut")
        q=dict(multicam_id=gid,record_in_frame=8,record_out_frame=9,angle=2)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        check(c,"reangled","flat-angle")
    assert frames["original"]==frames["undo"]and frames["extracted"]==frames["redo"]==frames["reopened"]
    assert [i for i,(x,y)in enumerate(zip(frames["extracted"],frames["reangled"]))if x!=y]==[8]
    assert all(x["float32_bit_mismatches"]==0 for x in mixes.values())
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_sha256=sources,fps=FPS,
        complete_f32_frames=len(frames)*END,complete_f32_picture_bytes=len(frames)*END*W*H*16,
        exact_pcm16_codes=sum(x["pcm16_codes"]for x in mixes.values()),float32_bit_mismatches=sum(x["float32_bit_mismatches"]for x in mixes.values()),
        old_extract_span=[START,STOP],removed_record_samples=SHIFT,managed_reels=rows,
        linked_jl_splits=True,untouched_locked_foreground=True,stale_identity_collision_scope_refusals=True,
        all_original_hashes_unchanged=True,complete_rgba_hashes=frames,
        credit="Mount Hood by Pastelitodepapa and speedboat by bellergy, CC0; generated nonmusical technical PCM.")
    visuals(out,proof,args.preview)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items()if k!="complete_rgba_hashes"}))


if __name__=="__main__":main()

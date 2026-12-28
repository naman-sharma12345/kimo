#!/usr/bin/env python3
"""Reviewed immutable donor scene insertion on actual licensed CC0 stock.
See docs/editorial/live-scene-insert.md.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image,ImageDraw
from linked_range_extract_stock import audio as add_audio,picture
from linked_sound_roll_stock import generate
from native_multicam_camera_replace_stock import display
from native_multicam_extract_stock import layer,track,linked_picture,graphic
from native_multicam_record_resize_stock import pictures
from native_multicam_recorder_slip_stock import (
    FPS,H,W,Kimo,bwf,checked_original,hashfile,new,nt_reel,prep_video,refuse,samp,snap,sound,t,
)
from native_section_permutation_stock import BASE,REELS,LINKED,GRAPH,expected_audio as selected_original
OLD,NEW=30,35
SRC=(20,25)
DEST=15
INSERT=[(0,12,15,3),(1,15,16,10),(2,16,18,8),(0,18,19,4),(2,19,20,8),
        (0,20,21,6),(1,21,26,6),(2,26,28,8),(0,28,29,4),(2,29,30,8)]
ANGLE=[INSERT[0],(2,15,16,7),*INSERT[2:]]
LINKED_INSERT=[(11,15,2),(20,29,6),(15,19,11)]
GRAPH_INSERT=[(11,15),(20,29),(15,19)]
PLAN,APPLY="plan_live_scene_insert","apply_live_scene_insert"


def slate(c,after=False):
    tr=track(c,"Selected endpoint slate")
    layer(c,tr,34 if after else 29,35 if after else 30,[.2,.3,.4])
    return tr


def foreground(c):
    tr=track(c,"Locked ordinary foreground")
    layer(c,tr,0,OLD,[.1,.3,.2],.1)
    c("set_track",track_id=tr,locked=True)
    return tr


def flat(c,reels,rows,after):
    new(c);slate(c,after)
    ids=[c("import_media",path=str(p))["asset_id"]for p in reels]
    tr=track(c,"Independent original-only flat master")
    for i,lo,hi,src in rows:picture(c,tr,ids[i],lo,hi,src)
    linked_picture(c,track(c,"Independent original-only B-camera"),ids[2],LINKED_INSERT if after else LINKED)
    graphic(c,track(c,"Independent selected graphic"),GRAPH_INSERT if after else GRAPH)
    foreground(c)


def expected_audio(raw,external,bed):
    # W34's independent source-word and 257-tap f64 recorder reference.
    selected,_=selected_original(raw,external)
    inserted=np.concatenate((selected[:,:samp(DEST)],selected[:,samp(SRC[0]):samp(SRC[1])],selected[:,samp(DEST):]),axis=1)
    assert inserted.shape[1]==samp(NEW)
    # Locked ordinary PCM is separate from the selected splice. It remains
    # on its original record clock in both output oracles, and mixes LAST.
    lo,hi=samp(2)+13,samp(25)-17
    fixed=bed[101:101+hi-lo].T.astype("<f4")/32768
    selected[:,lo:hi]+=fixed
    inserted[:,lo:hi]+=fixed
    assert max(np.max(np.abs(selected)),np.max(np.abs(inserted)))<.5
    return selected,inserted


def visuals(out,proof,preview):
    width=1032
    views=[("original","Original approved sequence",BASE),("inserted","Copy scene into frame 15",INSERT),("reangled","Re-angle the donor copy only",ANGLE)]
    def row(im,d,f,y):
        for j,(label,title,rows)in enumerate(views):
            x=15+j*336;d.text((x,y),title,font_size=16,fill="white")
            if j==0 and f>=OLD:
                d.rectangle((x,y+25,x+W-1,y+25+H-1),fill="#111b28",outline="#597184")
                d.text((x+45,y+100),"Beyond original program end",font_size=16,fill="#b5cbdc")
            else:im.paste(display(out/f"{label}-{f:02d}.exr"),(x,y+25))
            d.text((x,y+209),f"Record frame {f:02d}",font_size=15,fill="#b5cbdc")
            for i,a,b,_ in rows:d.rectangle((x+a*9,y+236,x+b*9-1,y+251),fill=["#438b85","#b47d50","#6968aa"][i])
            a,b=SRC if j==0 else (DEST,DEST+SRC[1]-SRC[0])
            d.rectangle((x+a*9,y+231,x+b*9,y+255),outline="#e7b975",width=2)
            d.line((x+f*9+4,y+230,x+f*9+4,y+256),fill="white",width=2)
    panel=Image.new("RGB",(width,695),"#111b28");d=ImageDraw.Draw(panel)
    d.text((15,12),"KIMO / Insert an approved scene without flattening",font_size=27,fill="white")
    d.text((15,50),"Copy the original donor; ripple its original occurrence intact. The copied angles remain editable.",font_size=16,fill="#b5cbdc")
    for n,f in enumerate((15,25)):row(panel,d,f,88+275*n)
    d.text((15,660),f"30 to 35 frames | +8,008 record samples | {proof['complete_f32_frames']} exact F32 frames | {proof['exact_pcm16_codes']:,} PCM16 codes",font_size=18,fill="#8ce0c3")
    panel.save(out/"native-live-scene-insert-stock.png")
    if preview:
        dest=out/"native-live-scene-insert-preview.mp4";raw=bytearray()
        for f in range(NEW):
            im=Image.new("RGB",(width,348),"#111b28");d=ImageDraw.Draw(im)
            d.text((15,12),"KIMO / Copy once, edit each live scene independently",font_size=25,fill="white")
            row(im,d,f,49)
            d.text((15,320),"Actual native 29.97 fps frames, slowed to 4 fps for silent review.",font_size=15,fill="#b5cbdc")
            raw.extend(im.tobytes())
        subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s",f"{width}x348","-r","4","-i","pipe:0","-an",
            "-c:v","libx264","-threads:v","1","-crf","17","-pix_fmt","yuv420p","-movflags","+faststart",str(dest)],input=raw,check=True)
        p=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames","-show_entries","stream=codec_type,nb_read_frames:format=duration","-of","json",str(dest)]))
        assert len(p["streams"])==1 and p["streams"][0]["codec_type"]=="video"
        assert int(p["streams"][0]["nb_read_frames"])==NEW and abs(float(p["format"]["duration"])-NEW/4)<.001
        proof["preview"]=dict(filename=dest.name,sha256=hashfile(dest),duration_seconds=NEW/4,audio=False)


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
    audio=[out/f for f in ("boom48.wav","radio96.wav","j48.wav","l48.wav","locked48.wav")]
    raw=[bwf(audio[0],48000,7,"BOOM"),bwf(audio[1],96000,19,"RADIO")]
    external=[generate(audio[2],37),generate(audio[3],43)];bed=generate(audio[4],67)
    expected=expected_audio(raw,external,bed)
    sources={str(q):hashfile(q)for q in [*orig,*reels,*audio]}
    exe=str(args.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    frames,mixes={},{}
    def check(c,label,ref):
        visible=label in ("original","inserted","reangled");end=OLD if ref=="flat-base" else NEW
        keep=range(end)if args.preview and visible else (15,25)if visible else ()
        frames[label]=pictures(c,out,label,ref,keep,end_frame=end)
        mixes[label]=sound(c,out,label,expected[ref!="flat-base"],sample_count=samp(end))
    for label,rows,after in [("flat-base",BASE,False),("flat-insert",INSERT,True),("flat-angle",ANGLE,True)]:
        with Kimo(exe=exe,timeout=240)as k:
            flat(k.call,reels,rows,after);pictures(k.call,out,label,end_frame=NEW if after else OLD)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);endpoint=slate(c)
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
        fixed=track(c,"Locked original PCM")
        add_audio(c,fixed,ids[7],samp(2)+13,samp(25)-17,101)
        c("set_track",track_id=fixed,locked=True)
        c("add_marker",time=t(12),duration=t(2),name="Original note")
        c("add_marker",time=t(22),name="Donor action")
        a,b=[x["track_id"]for x in assembled]
        req=dict(source_in_frame=20,source_out_frame=25,destination_record_frame=15,sync_track_ids=[endpoint,a,b,v,*mts,gr],
            marker_mode="ripple_copy",managed_multicam_overlap_track_ids=[v,*mts,gr,fg,fixed])
        before=snap(c,out,"original");check(c,"original","flat-base")
        def blocked(q,why):
            p=c(PLAN,**q);assert not p["admissible"]and why in p["blocker"],p
            refuse(c,APPLY,why,**q,expected_plan_sha256=p["plan_sha256"])
        blocked(req|{"destination_record_frame":16},"common picture/48 kHz sample lattice")
        blocked(req|{"source_out_frame":24},"common picture/48 kHz sample lattice")
        blocked(req|{"source_in_frame":6,"source_out_frame":11,"destination_record_frame":16},"orphan linked J/L")
        blocked(req|{"destination_record_frame":0},"retained camera/recorder availability")
        blocked(req|{"sync_track_ids":[endpoint,a,b,v,mts[0],gr]},"explicit sync track scope")
        blocked(req|{"sync_track_ids":[endpoint,a,v,*mts,gr]},"unselected managed reel")
        blocked(req|{"managed_multicam_overlap_track_ids":[]},"ordinary overlap authorization")
        blocked(req|{"sync_track_ids":[a,b,v,*mts,gr],"managed_multicam_overlap_track_ids":[endpoint,v,*mts,gr,fg,fixed]},"program duration")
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
        changes=r["changes"];groups=changes["managed_reels"]
        copies=[q for g in groups for q in g["surviving_reels"]if q.get("donor_copy")]
        assert len(copies)==changes["copied_managed_reels"]==2
        assert (changes["original_program_frames"],changes["new_program_frames"])==(OLD,NEW)
        assert (changes["ripple_record_samples"],changes["donor_record_sample_delta"])==(8008,-8008)
        copy=copies[0];gid=copy["multicam_id"]
        assert (copy["record_in_frame"],copy["record_out_frame"])==(15,18)
        assert copy["fixed_audio_clips"][1]["native_source_in_sample"]==9403+2*(samp(20)-samp(12))
        assert [(x["record_in_frame"],x["record_out_frame"],x["source_in_frame"])for x in copy["camera_availability"]]==[(x-5,y-5,z)for x,y,z in REELS[0][2]]
        after=snap(c,out,"inserted")
        assert len(after["editorial"]["multicams"])==5 and len(after["editorial"]["av_links"])==3
        orig_full=after["editorial"]["multicams"][assembled[1]["multicam_id"]]
        clone_full=after["editorial"]["multicams"][copies[1]["multicam_id"]]
        assert orig_full["generated_ids"]==before["editorial"]["multicams"][assembled[1]["multicam_id"]]["generated_ids"]
        assert set(orig_full["generated_ids"].values()).isdisjoint(clone_full["generated_ids"].values())
        assert {x["id"]for x in orig_full["angles"]}.isdisjoint(x["id"]for x in clone_full["angles"])
        for tr in (fg,fixed):assert next(x for x in before["tracks"]if x["id"]==tr)==next(x for x in after["tracks"]if x["id"]==tr)
        assert len(changes["markers"])==2
        check(c,"inserted","flat-insert")
        c("undo");check(c,"undo","flat-base")
        c("redo");check(c,"redo","flat-insert")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"inserted.kimo"));check(c,"reopened","flat-insert")
        q=dict(multicam_id=gid,record_in_frame=15,record_out_frame=16,angle=2)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        check(c,"reangled","flat-angle")
    assert frames["original"]==frames["undo"]and frames["inserted"]==frames["redo"]==frames["reopened"]
    assert [i for i,(x,y)in enumerate(zip(frames["inserted"],frames["reangled"]))if x!=y]==[15]
    assert all(x["float32_bit_mismatches"]==0 for x in mixes.values())
    assert all(hashfile(Path(p))==h for p,h in sources.items())
    n=sum(len(x)for x in frames.values())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_sha256=sources,fps=FPS,
        original_program_frames=OLD,new_program_frames=NEW,donor_original_frames=SRC,insert_destination_frame=DEST,ripple_samples=8008,
        complete_f32_frames=n,complete_f32_picture_bytes=n*W*H*16,
        exact_pcm16_codes=sum(x["pcm16_codes"]for x in mixes.values()),float32_bit_mismatches=sum(x["float32_bit_mismatches"]for x in mixes.values()),
        managed_reels=groups,scene_markers=changes["markers"],complete_rgba_hashes=frames,
        immutable_pre_edit_donor=True,whole_reel_clone_ids_distinct=True,independent_copy_reangle=True,locked_PCM_and_picture_unchanged=True,
        credit="Mount Hood by Pastelitodepapa and speedboat by bellergy (CC0); generated nonmusical technical PCM.")
    visuals(out,proof,args.preview)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items()if k!="complete_rgba_hashes"}))


if __name__=="__main__":main()

#!/usr/bin/env python3
"""Actual reviewed native 48/96 recorder transitions on real silent CC0 cuts.
Independent source-word + 257-tap f64 FIR + integer record envelope oracle.
"""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess

import numpy as np
from PIL import Image,ImageDraw
from native_multicam_camera_replace_stock import display
from native_multicam_extract_stock import track,layer
from native_multicam_record_resize_stock import pictures
from native_multicam_recorder_slip_stock import (
    FPS,H,W,Kimo,bwf,chunk,checked_original,hashfile,new,nt_reel,prep_video,protect,
    refuse,samp,snap,sound,t,read_float,
)
from linked_range_extract_stock import picture

END=14
N=(END*1001*48000+29999)//30000
CUT=samp(7);BEFORE,AFTER=480,720;LO,HI=CUT-BEFORE,CUT+AFTER
PLAN,APPLY,CLEAR="plan_managed_recorder_crossfade","apply_managed_recorder_crossfade","clear_managed_recorder_crossfade"


def stereo96(path,seed,role):
    # Original independently authored stereo PCM24 BWF. Distinct L/R signals,
    # odd native source origins exercised independently in both channels.
    rate=96000;i=np.arange(rate+1,dtype=np.int64)[:,None];ch=np.arange(2,dtype=np.int64)[None,:]
    samples=((i*7981+(i*i%7919)*31+ch*183791+seed*22271)%1900001-950000).astype("<i4")
    raw=samples.view(np.uint8).reshape(-1,4)[:,:3].copy().tobytes()
    fmt=struct.pack("<HHIIHH",1,2,rate,6*rate,6,24)
    bext=bytearray(602);bext[:13]=b"Test recorder";bext[320:330]=b"2026-12-28";bext[330:338]=b"01:02:03"
    struct.pack_into("<QH",bext,338,rate*371+97,1)
    xml=f"<BWFXML><PROJECT>{role}</PROJECT></BWFXML>".encode()
    payload=b"WAVE"+chunk(b"bext",bext)+chunk(b"fmt ",fmt)+chunk(b"fact",struct.pack("<I",len(samples)))+chunk(b"iXML",xml)+chunk(b"data",raw)
    path.write_bytes(b"RIFF"+struct.pack("<I",len(payload))+payload)
    return samples.astype(np.float64)/8388608.


def fixed_audio(c,tr,asset,first):
    clip=c("add_audio_clip",track_id=tr,asset_id=asset,start=0.,duration=samp(END)/48000,in_point=first/48000,volume=.5)["clip_id"]
    c("set_native_pcm_clock",clip_id=clip)
    return clip


def foreground(c,tr):
    layer(c,tr,0,END,[.2,.1,.3],.2)


def flat(c,reels):
    new(c);protect(c)
    tr=track(c,"Independent original-only master")
    ids=[c("import_media",path=str(p))["asset_id"]for p in reels]
    picture(c,tr,ids[0],1,7,3);picture(c,tr,ids[1],7,13,12)
    foreground(c,track(c,"Independent ordinary foreground"))


def oracle(raw,law=None):
    # Independent normalized 257-tap symmetric f64 sinc, no Kimo coeffs.
    tap=np.arange(-128,129,dtype=np.float64)
    h=2*(22500/96000)*np.sinc(2*(22500/96000)*tap)*np.i0(10.5*np.sqrt(np.maximum(0,1-(tap/128)**2)))/np.i0(10.5)
    h/=h.sum()
    result=np.zeros((2,N),dtype="<f4")
    n=samp(END)
    lower=(raw[4][117:117+n]*np.sqrt(.5)).astype("<f4")*np.float32(.5)
    upper=(raw[5][319:319+n]*np.sqrt(.5)).astype("<f4")*np.float32(.5)
    result[:,:n]+=lower
    for i,(start,end,first48,first96)in enumerate([(samp(1),CUT,4701,9403),(CUT,samp(13),9001,12031)]):
        a,b=(start,end)if law is None else (start,HI)if i==0 else (LO,end)
        samples=np.arange(a,b)
        native48=(raw[2*i][first48+samples-start]*np.sqrt(.5)).astype("<f4")
        centers=first96+2*(samples-start)
        assert centers.min()>=128 and centers.max()+128<len(raw[2*i+1])
        native96=(np.lib.stride_tricks.sliding_window_view(raw[2*i+1],257,axis=0)[centers-128]@h).astype("<f4").T
        gain=np.ones(len(samples),dtype="<f4")
        if law:
            active=(samples>=LO)&(samples<HI)
            u=(samples[active]-LO)/(BEFORE+AFTER)
            gain[active]=((np.sin(np.pi*u/2)if i else np.cos(np.pi*u/2))if law=="equal_power"else (u if i else 1-u)).astype("<f4")
        result[:,a:b]+=native48*gain
        result[:,a:b]+=native96*gain
    result[:,:n]+=upper
    assert np.max(np.abs(result))<.5
    return result


def visuals(out,proof,preview):
    width=1032
    im=Image.new("RGB",(width,805),"#111b28");d=ImageDraw.Draw(im)
    d.text((15,12),"KIMO / Real source-handle crossfade on live multicamera reels",font_size=24,fill="white")
    d.text((15,50),"Licensed stock picture is unchanged; actual 48 kHz / 96 kHz recorder sound overlaps at the exact cut.",font_size=16,fill="#b5cbdc")
    for j,(label,name)in enumerate((("original","Hard cut"),("linear","Linear source crossfade"),("power","Equal-power source crossfade"))):
        x=15+j*336;d.text((x,87),name,font_size=17,fill="white")
        im.paste(display(out/f"{label}-07.exr"),(x,111))
        d.text((x,296),"Same record frame 7",font_size=15,fill="#b5cbdc")
    d.text((15,339),f"Verified native stereo output, exact record overlap [{LO:,}, {HI:,})  |  cut sample {CUT:,}",font_size=19,fill="white")
    base=np.fromfile(out/"original-mix.f32","<f4").reshape(2,N)[0]
    lin=np.fromfile(out/"linear-mix.f32","<f4").reshape(2,N)[0]
    powr=np.fromfile(out/"power-mix.f32","<f4").reshape(2,N)[0]
    # Show actual 81 output stereo-left samples straddling the cut; no
    # smoothed synthetic wave or normalized shape is substituted.
    a,b=CUT-40,CUT+41;scale=max(.01,np.max(np.abs(np.stack((base[a:b],lin[a:b],powr[a:b])))))
    for row,(name,data,col)in enumerate((("Hard cut",base,"#a6c6d4"),("Linear",lin,"#80e1c5"),("Equal power",powr,"#efb56c"))):
        y=407+103*row;d.text((15,y-10),name,font_size=17,fill=col);d.line((165,y,1009,y),fill="#576c75")
        d.line([(165+i*844/(b-a-1),y-float(z)*38/scale)for i,z in enumerate(data[a:b])],fill=col,width=2)
        d.line((587,y-42,587,y+42),fill="white",width=1)
    d.text((15,737),f"{proof['complete_f32_frames']} exact full picture frames | {proof['exact_pcm16_codes']:,} exact PCM16 codes",font_size=21,fill="#80e1c5")
    d.text((15,771),"Original physical FIR handles; unchanged picture, clip IDs and unrelated locked PCM above/below.",font_size=16,fill="#b5cbdc")
    im.save(out/"native-managed-recorder-crossfade-stock.png")
    if preview:
        # Display-only silent excerpt, slowed for independent camera-cut
        # inspection; sound proof lives in native WAV and F32 outputs.
        dest=out/"native-managed-recorder-crossfade-preview.mp4";raw=bytearray()
        for f in range(END):
            tile=Image.new("RGB",(width,348),"#111b28");d=ImageDraw.Draw(tile)
            d.text((15,12),"KIMO / Source-backed dialogue seam, picture untouched",font_size=25,fill="white")
            for j,(label,name)in enumerate((("original","Hard cut"),("linear","Linear"),("power","Equal power"))):
                x=15+j*336;d.text((x,57),name,font_size=17,fill="white")
                tile.paste(display(out/f"{label}-{f:02d}.exr"),(x,80))
                d.text((x,267),f"Record frame {f}",font_size=15,fill="#b5cbdc")
            d.text((15,318),"Actual picture at 4 fps, silent display-only; compare verified native WAV mixes separately.",font_size=15,fill="#b5cbdc")
            raw.extend(tile.tobytes())
        subprocess.run(["ffmpeg","-nostdin","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s",f"{width}x348","-r","4","-i","pipe:0","-an","-c:v","libx264","-threads:v","1","-crf","17","-pix_fmt","yuv420p","-movflags","+faststart",str(dest)],input=raw,check=True)
        p=json.loads(subprocess.check_output(["ffprobe","-v","error","-count_frames","-show_entries","stream=codec_type,nb_read_frames:format=duration","-of","json",str(dest)]))
        assert len(p["streams"])==1 and p["streams"][0]["codec_type"]=="video" and int(p["streams"][0]["nb_read_frames"])==END
        proof["preview"]=dict(filename=dest.name,sha256=hashfile(dest),duration_seconds=END/4,audio=False)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for key in ("binary","stock","output"):p.add_argument(key,type=Path)
    p.add_argument("--preview",action="store_true");args=p.parse_args()
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(args.stock.resolve(),"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(args.stock.resolve(),"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,first)in enumerate(zip(orig,(20,60))):
        tmp,r=out/f"cam{i}-25.mov",out/f"cam{i}-ntsc.mov";prep_video(src,tmp,first);nt_reel(tmp,r);reels.append(r)
    audio=[out/f for f in ("L48.wav","L96.wav","R48.wav","R96.wav","lower.wav","upper.wav")]
    raw=[bwf(audio[0],48000,7,"L_BOOM"),stereo96(audio[1],19,"L_RADIO"),bwf(audio[2],48000,31,"R_BOOM"),
        stereo96(audio[3],37,"R_RADIO"),bwf(audio[4],48000,53,"LOWER"),bwf(audio[5],48000,59,"UPPER")]
    expected={k:oracle(raw,law)for k,law in [("hard",None),("linear","linear"),("power","equal_power")]}
    source_hashes={str(p):hashfile(p)for p in [*orig,*reels,*audio]}
    exe=str(args.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    frames,mixes={},{}
    def check(c,label,law):
        visible=label in ("original","linear","power");keep=range(END)if visible and args.preview else (7,)if visible else ()
        frames[label]=pictures(c,out,label,"flat",keep,end_frame=END)
        mixes[label]=sound(c,out,label,expected[law],sample_count=N)
    with Kimo(exe=exe,timeout=240)as k:
        flat(k.call,reels);pictures(k.call,out,"flat",end_frame=END)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);protect(c)
        ids=[c("import_media",path=str(q))["asset_id"]for q in [*reels,*audio]]
        c("pin_original_media",asset_ids=ids)
        lower=track(c,"Protected lower PCM");fixed_audio(c,lower,ids[6],117);c("set_track",track_id=lower,locked=True)
        def pair(plan,apply,q):
            p=c(plan,**q);return c(apply,**q,expected_plan_sha256=p["plan_sha256"])
        reels_assembled=[]
        for lo,hi,angle,bo,ra,i in [(1,7,0,4701,9403,2),(7,13,1,9001,12031,4)]:
            q=dict(record_in_frame=lo,record_out_frame=hi,
                cameras=[dict(role=r,asset_id=ids[j],record_in_frame=0,record_out_frame=14,source_in_frame=src)
                for j,(r,src)in enumerate([("wide",2),("reverse",5)])],
                sound=[dict(role=r,asset_id=ids[i+j],source_in_sample=o,source_clock="native_wave",source_rate_hz=rate)
                for j,(r,o,rate)in enumerate([("boom",bo,48000),("radio",ra,96000)])],
                picture_segments=[dict(angle=angle,record_in_frame=lo,record_out_frame=hi)])
            reels_assembled.append(pair("plan_native_multicam_assembly","apply_native_multicam_assembly",q))
        upper=track(c,"Protected upper PCM and overlay");fixed_audio(c,upper,ids[7],319);foreground(c,upper);c("set_track",track_id=upper,locked=True)
        left,right=[x["multicam_id"]for x in reels_assembled]
        req=dict(left_multicam_id=left,right_multicam_id=right,before_samples=BEFORE,after_samples=AFTER,law="linear",
            role_pairs=[dict(left_role="boom",right_role="boom"),dict(left_role="radio",right_role="radio")])
        before=snap(c,out,"original");check(c,"original","hard")
        refuse(c,PLAN,"128 real native FIR handles",**(req|{"before_samples":5952}))
        refuse(c,PLAN,"leading native source handle",**(req|{"before_samples":7000}))
        refuse(c,PLAN,"every recorder role",**(req|{"role_pairs":req["role_pairs"][:1]}))
        refuse(c,PLAN,"duplicate role",**(req|{"role_pairs":[req["role_pairs"][0]]*2}))
        tr=reels_assembled[0]["track_id"];c("set_track",track_id=tr,locked=True);refuse(c,PLAN,"unlocked",**req);c("set_track",track_id=tr,locked=False)
        p=c(PLAN,**req)
        assert (p["cut_sample"],p["record_in_sample"],p["record_out_sample"])==(CUT,LO,HI)
        refuse(c,APPLY,"stale",**(req|{"after_samples":721}),expected_plan_sha256=p["plan_sha256"])
        path=audio[3];st,bs=path.stat(),path.read_bytes()
        try:
            path.write_bytes(bs[:-1]+bytes([bs[-1]^1]));os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
            refuse(c,APPLY,"identity",**req,expected_plan_sha256=p["plan_sha256"])
        finally:path.write_bytes(bs);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        r=c(APPLY,**req,expected_plan_sha256=p["plan_sha256"]);fid=r["crossfade_id"]
        linear=snap(c,out,"linear");assert linear["kimo"]["schema_version"]==33
        assert before["tracks"]==linear["tracks"] and before["editorial"]["multicams"]==linear["editorial"]["multicams"]
        assert linear["editorial"]["managed_recorder_crossfades"][fid]==r["transition"]
        check(c,"linear","linear")
        # Whole mix and inspected subrange use the same production PCM,
        # including all unrelated protected lower and upper audio.
        range_buf=read_float(c,"mix",N)
        assert range_buf.tobytes()==np.fromfile(out/"linear-mix.f32","<f4").tobytes()
        import base64
        x=c("read_samples",target="mix",stage="post_mix",start=(LO-13)/48000,end=(HI+19)/48000,
            channels="all",format="base64_f32le",max_samples=HI-LO+32)
        assert base64.b64decode(x["data"])==range_buf[:,LO-13:HI+19].copy().tobytes()
        refuse(c,PLAN,"disjoint reel owners",**req)
        refuse(c,"plan_multicam_split","managed recorder crossfade",multicam_id=right,split_record_frame=10)
        refuse(c,"export_aaf","crossfade",path=str(out/"unsupported.aaf"))
        c("undo");check(c,"undo","hard")
        c("redo");check(c,"redo","linear")
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"linear.kimo"));check(c,"reopened","linear")
        c(CLEAR,crossfade_id=fid);check(c,"cleared","hard")
        c("undo");check(c,"undo-clear","linear")
        c("redo");check(c,"redo-clear","hard")
        q=req|{"law":"equal_power"};p=c(PLAN,**q);r2=c(APPLY,**q,expected_plan_sha256=p["plan_sha256"])
        check(c,"power","power");snap(c,out,"power")
    assert all(x==frames["original"]for x in frames.values())
    hard=np.fromfile(out/"original-mix.f32","<f4").reshape(2,N)
    for label in ("linear","power"):
        changed=np.fromfile(out/f"{label}-mix.f32","<f4").reshape(2,N)
        assert np.array_equal(changed[:,:LO],hard[:,:LO])and np.array_equal(changed[:,HI:],hard[:,HI:])
        assert not np.array_equal(changed[:,LO:HI],hard[:,LO:HI])
    assert all(x["float32_bit_mismatches"]==0 for x in mixes.values())
    assert all(hashfile(Path(p))==h for p,h in source_hashes.items())
    n=sum(len(x)for x in frames.values())
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_sha256=source_hashes,fps=FPS,
        complete_f32_frames=n,complete_f32_picture_bytes=n*W*H*16,
        exact_pcm16_codes=sum(x["pcm16_codes"]for x in mixes.values()),float32_bit_mismatches=sum(x["float32_bit_mismatches"]for x in mixes.values()),
        cut_sample=CUT,overlap_record_samples=[LO,HI],linear_transition=r["transition"],equal_power_transition=r2["transition"],
        complete_rgba_hashes=frames,picture_geometry_unchanged=True,unrelated_locked_PCM_unchanged=True,
        exterior_mix_bit_exact=True,physical_source_FIR_guards=True,stale_edit_and_unsupported_export_refused=True,
        credit="Mount Hood by Pastelitodepapa and speedboat by bellergy (CC0); generated original nonmusical technical PCM.")
    visuals(out,proof,args.preview)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items()if k!="complete_rgba_hashes"}))


if __name__=="__main__":main()

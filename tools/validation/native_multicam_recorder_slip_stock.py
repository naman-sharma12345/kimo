#!/usr/bin/env python3
"""Actual Kimo managed multicam native recorder phase/slip.

Three controlled takes from two licensed CC0 silent source originals, and
two independently authored mono PCM24 BWF technical signals (48k/96k).
No music and no claim of physical multicamera sync. The independent
257-tap f64 Kaiser-sinc oracle does not use any Kimo sample output.
Usage: python native_multicam_recorder_slip_stock.py KIMO-MCP STOCK-DIR OUT
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import struct
import sys
import wave

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw

from linked_source_patch_stock import checked_original, prep_video
from linked_sound_roll_stock import nt_reel, hashfile, samp, t, W,H,FPS,SR
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError

END=14
PROJECT_SAMPLES=(END*1001*48000+30000-1)//30000
LO,HI=samp(1),samp(13)
COUNT=HI-LO
A48,A96=321,641
AVAIL=[(0,7,2),(4,10,5),(8,15,7)]
INITIAL=[(0,1,5),(1,5,9),(2,9,13)]
REANGLE=[(0,1,4),(1,4,9),(2,9,13)]
KEEP={4,5,9,12}

def new(c):
    c("new_project",width=W,height=H,fps=FPS)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})

def protect(c):
    tid=c("add_track",name="Protected exterior")["track_id"]
    for a,b,col in [(0,1,[.2,.1,.3]),(13,14,[.4,.3,.1])]:
        c("add_clip",track_id=tid,source_type="solid",start=t(a),duration=t(b-a),color=col)
    c("set_track",track_id=tid,locked=True);return tid

def direct(c,reels,segments):
    new(c);protect(c);v=c("add_track",name="Independent flat original picture")["track_id"]
    ids=[c("import_media",path=str(p))["asset_id"]for p in reels]
    for i,a,b in segments:
        q=c("add_clip",track_id=v,asset_id=ids[i],source_type="media",start=t(a),duration=t(b-a),in_point=t(AVAIL[i][2]+a-AVAIL[i][0]))["clip_id"]
        c("set_audio",clip_id=q,mute=True)

def image(path):
    with OpenEXR.File(str(path),separate_channels=True)as f:a=np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1)
    assert a.dtype==np.float32 and a.shape==(H,W,4)and np.isfinite(a).all()
    return a

def frames(c,out,label,ref=None):
    result=[]
    for i in range(END):
        p=out/f"{label}-{i:03}.exr";c("render_float_exr",time=t(i),path=str(p));a=image(p);raw=a.tobytes()
        if ref:
            b=image(out/f"{ref}-{i:03}.exr")
            assert raw==b.tobytes(),(label,i,float(np.max(np.abs(a-b))))
            if label not in ("assembled","slipped","reangled")or i not in KEEP:p.unlink()
        result.append(hashlib.sha256(raw).hexdigest())
    return result

def chunk(k,v):
    return k+struct.pack("<I",len(v))+v+(b"\0"if len(v)%2 else b"")

def bwf(path,rate,seed,role):
    # Native original 24-bit words and true odd-length data payload/padding.
    i=np.arange(rate+1,dtype=np.int64)
    words=((i*7981+(i*i%7919)*31+seed*22271)%1900001-950000).astype("<i4")
    raw=words.view(np.uint8).reshape(-1,4)[:,:3].copy().tobytes()
    fmt=struct.pack("<HHIIHH",1,1,rate,3*rate,3,24)
    bext=bytearray(602);bext[:13]=b"Test recorder";bext[320:330]=b"2026-12-28";bext[330:338]=b"01:02:03"
    struct.pack_into("<QH",bext,338,rate*371+97,1)
    xml=f"<BWFXML><TRACK_LIST><TRACK_COUNT>1</TRACK_COUNT><TRACK><CHANNEL_INDEX>1</CHANNEL_INDEX><INTERLEAVE_INDEX>1</INTERLEAVE_INDEX><NAME>{role}</NAME></TRACK></TRACK_LIST></BWFXML>".encode()
    v=b"WAVE"+chunk(b"bext",bext)+chunk(b"fmt ",fmt)+chunk(b"fact",struct.pack("<I",len(words)))+chunk(b"iXML",xml)+chunk(b"data",raw)
    path.write_bytes(b"RIFF"+struct.pack("<I",len(v))+v)
    return words.astype(np.float64)/8388608.

def oracle(x,y,first48,first96,first_frame=1,exclusive_frame=13):
    lo,hi=samp(first_frame),samp(exclusive_frame);count=hi-lo
    # Independent signed-tap convolution; no access to engine coefficients.
    offset=np.arange(-128,129,dtype=np.float64)
    h=2*(22500/96000)*np.sinc(2*(22500/96000)*offset)*np.i0(10.5*np.sqrt(np.maximum(0,1-(offset/128)**2)))/np.i0(10.5)
    h/=h.sum()
    mic48=(x[first48:first48+count]*np.sqrt(.5)).astype("<f4")
    v=y*np.sqrt(.5);centers=first96+2*np.arange(count)
    assert centers.min()>=128 and centers.max()+128<len(v)
    mic96=(np.lib.stride_tricks.sliding_window_view(v,257)[centers-128]@h).astype("<f4")
    combined=np.zeros((2,PROJECT_SAMPLES),dtype="<f4");combined[:,lo:hi]=(mic48+mic96)[None,:]
    return combined,np.stack((mic48,mic48)),np.stack((mic96,mic96))

def read_float(c,target,n):
    p=c("read_samples",target=target,stage="post_mix"if target=="mix"else"post_filter",start=0.,end=n/SR,channels="all",format="base64_f32le",max_samples=n)
    assert p["rate"]==SR and p["n_samples"]==n and p["channels"]==2 and p["layout"]=="planar", {k:v for k,v in p.items()if k!="data"}
    raw=base64.b64decode(p["data"]);assert hashlib.sha256(raw).hexdigest()==p["hash"]
    return np.frombuffer(raw,dtype="<f4").reshape(2,n)

def sound(c,out,label,want,*,sample_count=PROJECT_SAMPLES):
    actual=read_float(c,"mix",sample_count);f=out/f"{label}-mix.f32";f.write_bytes(actual.tobytes())
    err=float(np.max(np.abs(actual-want)));assert err<=1e-7,(label,err)
    p=out/f"{label}.wav";c("export_audio",path=str(p))
    with wave.open(str(p),"rb")as fd:
        assert (fd.getnchannels(),fd.getsampwidth(),fd.getframerate())==(2,2,SR)
        got=np.frombuffer(fd.readframes(fd.getnframes()),dtype="<i2").reshape(-1,2)
    exp=(np.clip(want.T,-1,1)*32767).astype("<i2")
    assert got.shape==exp.shape,(label,got.shape,exp.shape)
    assert np.array_equal(got,exp),(label,np.flatnonzero(got!=exp)[:20])
    return dict(float32_words=int(actual.size),float32_max_abs=err,float32_bit_mismatches=int(np.count_nonzero(actual.view("<u4")!=want.view("<u4"))),pcm16_codes=int(got.size),pcm16_max_error=0)

def stems(c,out,label,m48,m96,w48,w96):
    l=read_float(c,f"clip:{m48}",COUNT);r=read_float(c,f"clip:{m96}",COUNT)
    assert l.tobytes()==w48.tobytes()
    err=float(np.max(np.abs(r-w96)));assert err<=1e-7,(label,err)
    (out/f"{label}-boom.f32").write_bytes(l.tobytes());(out/f"{label}-radio.f32").write_bytes(r.tobytes())
    return l,r,err

def snap(c,out,label):
    p=out/f"{label}.kimo";c("save_project",path=str(p));return json.loads(p.read_text())

def selected(p,clip_id):
    return next(q for tr in p["tracks"]for q in tr["clips"]if q["id"]==clip_id)

def refuse(c,tool,why,**a):
    try:c(tool,**a)
    except KimoError as e:assert why in str(e),(tool,why,str(e))
    else:raise AssertionError(f"{tool} accepted {why}")

def panel(out,p):
    im=Image.new("RGB",(1120,800),"#102138");d=ImageDraw.Draw(im)
    d.text((20,15),"KIMO  |  Native recorder phase slip",font_size=30,fill="white")
    d.text((20,54),"Actual CC0 picture and independent 48 / 96 kHz mono PCM24 BWF recorder words",font_size=17,fill="#bfe2ee")
    def tile(label,frame,x,caption):
        a=np.clip(image(out/f"{label}-{frame:03}.exr")[:,:,:3],0,1)
        rgb=np.where(a<=.0031308,a*12.92,1.055*np.power(a,1/2.4)-.055)
        im.paste(Image.fromarray(np.uint8(np.round(np.clip(rgb,0,1)*255))),(x,85))
        d.text((x,269),caption,font_size=15,fill="white")
    tile("assembled",4,20,"Before source slip | record frame 4")
    tile("slipped",4,352,"After 1 sample slip | same frame")
    tile("reangled",4,684,"Later picture re-angle | same sound")
    d.text((20,310),"One native 96 kHz sample = half a 48 kHz record sample",font_size=23,fill="white")
    d.text((20,344),"Fixed record sound window [1602, 20821)  |  exact radio source 641 to 642",font_size=17,fill="#c1e2ed")
    d.text((20,387),"Recorded output detail (actual native clip readback)",font_size=18,fill="#bfe2ee")
    y0=500;x0=225;width=840;h=80;n=45;start=234
    old=np.fromfile(out/"assembled-radio.f32",dtype="<f4").reshape(2,COUNT)[0,start:start+n]
    new=np.fromfile(out/"slipped-radio.f32",dtype="<f4").reshape(2,COUNT)[0,start:start+n]
    other=np.fromfile(out/"assembled-boom.f32",dtype="<f4").reshape(2,COUNT)[0,start:start+n]
    other2=np.fromfile(out/"slipped-boom.f32",dtype="<f4").reshape(2,COUNT)[0,start:start+n]
    scale=max(float(np.max(np.abs(np.stack([old,new,other])))),.01)
    d.line((x0,y0,x0+width,y0),fill="#758692")
    def line(a,x,y,col):
        d.line([(x+i*width/(n-1),y-float(v)*h/scale)for i,v in enumerate(a)],fill=col,width=2)
    line(old,x0,y0,"#efb65f");line(new,x0,y0,"#62e1cb")
    d.text((20,440),"96 kHz radio",font_size=18,fill="white");d.text((20,468),"Before",font_size=15,fill="#efb65f");d.text((20,493),"After",font_size=15,fill="#62e1cb")
    y1=635;d.line((x0,y1,x0+width,y1),fill="#758692")
    assert other.tobytes()==other2.tobytes()
    line(other,x0,y1,"#b0cde4")
    d.text((20,580),"48 kHz boom",font_size=18,fill="white");d.text((20,610),"Exactly unchanged",font_size=15,fill="#b0cde4")
    d.text((20,728),f"{p['complete_rgba_float32_comparisons']} exact full frames  |  {p['exact_pcm16_codes']:,} exact PCM16 codes",font_size=22,fill="#65e5cf")
    d.text((20,762),f"Independent Float32 mixer oracle max abs error {p['float32_mix_max_abs']:.3g}; full native sample phase and handles retained.",font_size=16,fill="#bfe2ee")
    im.save(out/"native-recorder-slip-stock.png")

def main():
    ap=argparse.ArgumentParser();ap.add_argument("binary",type=Path);ap.add_argument("stock",type=Path);ap.add_argument("output",type=Path);a=ap.parse_args()
    out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    orig=[checked_original(a.stock,"mthood.webm","3835d09b8ed499b1f808c39789da5be9c7990381"),
          checked_original(a.stock,"speedboat.webm","c696ff910e3b1f0812b418f39902f472d5be1b8b")]
    reels=[]
    for i,(src,k)in enumerate([(orig[0],20),(orig[1],60),(orig[0],120)]):
        tmp=out/f"cam{i}-25.mov";nt=out/f"cam{i}-ntsc.mov";prep_video(src,tmp,k);nt_reel(tmp,nt);reels.append(nt)
    wavs=[out/"boom48.wav",out/"radio96.wav"]
    raw=[bwf(wavs[0],48000,7,"BOOM"),bwf(wavs[1],96000,19,"RADIO")]
    old,boom,radio=oracle(*raw,A48,A96);slipped,boom2,radio2=oracle(*raw,A48,A96+1)
    both,boom3,radio3=oracle(*raw,A48-1,A96+1)
    assert boom.tobytes()==boom2.tobytes() and radio.tobytes()!=radio2.tobytes()
    hashes={str(p):hashfile(p)for p in [*orig,*reels,*wavs]}
    exe=str(a.binary.resolve());os.environ.update(KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off");os.environ.setdefault("KIMO_MEM_MB","512")
    images={};counts={}
    for label,segments in [("reference-before",INITIAL),("reference-after",REANGLE)]:
        with Kimo(exe=exe,timeout=240)as k:
            direct(k.call,reels,segments);images[label]=frames(k.call,out,label)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;new(c);protected=protect(c)
        ids=[c("import_media",path=str(p))["asset_id"]for p in [*reels,*wavs]];c("pin_original_media",asset_ids=ids)
        req=dict(record_in_frame=1,record_out_frame=13,
            cameras=[dict(role=r,asset_id=ids[i],record_in_frame=lo,record_out_frame=hi,source_in_frame=src)
                     for i,(r,(lo,hi,src))in enumerate(zip(["wide","side","reverse"],AVAIL))],
            sound=[dict(role="boom",asset_id=ids[3],source_in_sample=A48,source_clock="native_wave",source_rate_hz=48000),
                   dict(role="radio",asset_id=ids[4],source_in_sample=A96,source_clock="native_wave",source_rate_hz=96000)],
            picture_segments=[dict(angle=i,record_in_frame=lo,record_out_frame=hi)for i,lo,hi in INITIAL])
        q=json.loads(json.dumps(req));q["sound"][1]["source_rate_hz"]=48000;refuse(c,"plan_native_multicam_assembly","clock/rate",**q)
        q=json.loads(json.dumps(req));q["sound"][1]["source_in_sample"]=127;refuse(c,"plan_native_multicam_assembly","FIR handles",**q)
        p=c("plan_native_multicam_assembly",**req);r=c("apply_native_multicam_assembly",**req,expected_plan_sha256=p["plan_sha256"])
        g=r["multicam_id"];tr=r["track_id"];m48,m96=[q["clip_id"]for q in r["fixed_audio_clips"]]
        assert [q["native_pcm_clock"]["rate"]for q in r["fixed_audio_clips"]]==[48000,96000]
        base=snap(c,out,"assembled");assert base["kimo"]["schema_version"]==26
        fixed48=selected(base,m48);cert=selected(base,m96)["audio"]["native_pcm_clock"]
        images["assembled"]=frames(c,out,"assembled","reference-before");counts["assembled"]=sound(c,out,"assembled",old)
        b0,r0,e0=stems(c,out,"assembled",m48,m96,boom,radio)
        q=dict(multicam_id=g,recorder_clip_id=m96,delta_native_samples=1)
        p=c("plan_multicam_recorder_slip",**q);assert (p["old_source_in_sample"],p["new_source_in_sample"],p["source_rate_hz"])==(641,642,96000)
        refuse(c,"apply_multicam_recorder_slip","stale",**(q|{"delta_native_samples":2}),expected_plan_sha256=p["plan_sha256"])
        refuse(c,"plan_multicam_recorder_slip","FIR handles",**(q|{"delta_native_samples":-514}))
        c("set_track",track_id=tr,locked=True);refuse(c,"plan_multicam_recorder_slip","locked",**q);c("set_track",track_id=tr,locked=False)
        p=c("plan_multicam_recorder_slip",**q)
        src=wavs[1].read_bytes();st=wavs[1].stat();wavs[1].write_bytes(src[:-1]+bytes([src[-1]^1]));os.utime(wavs[1],ns=(st.st_atime_ns,st.st_mtime_ns))
        refuse(c,"apply_multicam_recorder_slip","identity",**q,expected_plan_sha256=p["plan_sha256"])
        wavs[1].write_bytes(src);os.utime(wavs[1],ns=(st.st_atime_ns,st.st_mtime_ns))
        p=c("plan_multicam_recorder_slip",**q);r=c("apply_multicam_recorder_slip",**q,expected_plan_sha256=p["plan_sha256"])
        assert r["picture_unchanged"]and r["other_recorders_unchanged"]
        after=snap(c,out,"slipped");assert selected(after,m48)==fixed48 and selected(after,m96)["audio"]["native_pcm_clock"]==cert
        images["slipped"]=frames(c,out,"slipped","reference-before");counts["slipped"]=sound(c,out,"slipped",slipped)
        b1,r1,e1=stems(c,out,"slipped",m48,m96,boom2,radio2);assert b0.tobytes()==b1.tobytes()
        phase_changed=int(np.count_nonzero(r0.view("<u4")!=r1.view("<u4")));assert phase_changed>1000
        c("undo");images["undo"]=frames(c,out,"undo","reference-before");counts["undo"]=sound(c,out,"undo",old)
        c("redo");images["redo"]=frames(c,out,"redo","reference-before");counts["redo"]=sound(c,out,"redo",slipped)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"assembled.kimo"))
        req=dict(base="file:"+str(out/"assembled.kimo"),theirs="file:"+str(out/"slipped.kimo"),merge_profile="verified_editorial",on_conflict="fail")
        q=c("project_merge",**req,dry_run=True);assert not q["admissible"]and "fixed audio recipe"in q["blocker"]
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"slipped.kimo"))
        images["reload"]=frames(c,out,"reload","reference-before");counts["reload"]=sound(c,out,"reload",slipped)
        q=dict(multicam_id=g,record_in_frame=4,record_out_frame=6,angle=1)
        p=c("plan_multicam_picture_range",**q);c("apply_multicam_picture_range",**q,expected_plan_sha256=p["plan_sha256"])
        state=snap(c,out,"reangled");fixed96=selected(state,m96)
        assert selected(state,m48)==fixed48 and fixed96==selected(after,m96)
        images["reangled"]=frames(c,out,"reangled","reference-after");counts["reangled"]=sound(c,out,"reangled",slipped)
    with Kimo(exe=exe,timeout=240)as k:
        c=k.call;c("load_project",path=str(out/"slipped.kimo"))
        marker=c("add_marker",time=t(10),name="Independent editor")["marker_id"]
        req=dict(base="file:"+str(out/"slipped.kimo"),theirs="file:"+str(out/"reangled.kimo"),merge_profile="verified_editorial",on_conflict="fail")
        p=c("project_merge",**req,dry_run=True);assert p["admissible"],p
        c("project_merge",**req,expected_plan_sha256=p["plan_sha256"])
        merged=snap(c,out,"merged");assert selected(merged,m48)==fixed48 and selected(merged,m96)==fixed96 and any(m["id"]==marker for m in merged["markers"])
        images["merged"]=frames(c,out,"merged","reference-after");counts["merged"]=sound(c,out,"merged",slipped)
        q=dict(multicam_id=g,recorder_clip_id=m48,delta_native_samples=-1)
        p=c("plan_multicam_recorder_slip",**q);c("apply_multicam_recorder_slip",**q,expected_plan_sha256=p["plan_sha256"])
        final=snap(c,out,"boom-slipped");assert selected(final,m96)==fixed96
        images["boom-slipped"]=frames(c,out,"boom-slipped","reference-after");counts["boom-slipped"]=sound(c,out,"boom-slipped",both)
        b2,r2,e2=stems(c,out,"boom-slipped",m48,m96,boom3,radio3);assert r1.tobytes()==r2.tobytes()
    assert all(hashfile(Path(p))==h for p,h in hashes.items())
    assert final["tracks"][0]==base["tracks"][0]and final["tracks"][0]["id"]==protected
    proof=dict(passed=True,binary_sha256=hashfile(Path(exe)),source_hashes=hashes,complete_frame_hashes=images,
        complete_rgba_float32_comparisons=END*len(counts),compared_picture_bytes=END*len(counts)*W*H*16,
        exact_pcm16_codes=sum(v["pcm16_codes"]for v in counts.values()),float32_mix_words=sum(v["float32_words"]for v in counts.values()),
        float32_mix_max_abs=max(v["float32_max_abs"]for v in counts.values()),float32_mix_bit_mismatches=sum(v["float32_bit_mismatches"]for v in counts.values()),float32_native_radio_max_abs=max(e0,e1,e2),
        float32_native_radio_bit_mismatches=sum(int(np.count_nonzero(a.view("<u4")!=b.view("<u4"))) for a,b in [(r0,radio),(r1,radio2),(r2,radio3)]),
        float32_by_run=counts,record_sample_range=[LO,HI],native_source_offsets_before=[A48,A96],native_source_offsets_after_radio=[A48,A96+1],
        native_source_offsets_final=[A48-1,A96+1],radio_phase_changed_float32_words=phase_changed,
        isolated_other_recorder_float32_bit_identical=True,originals_unchanged=True,stale_handle_rate_lock_and_fixed_recipe_merge_refused=True,
        picture_and_other_recorder_preserved=True,automatic_sync_claimed=False)
    panel(out,proof);(out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({k:v for k,v in proof.items()if k!="complete_frame_hashes"}))
if __name__=="__main__":main()

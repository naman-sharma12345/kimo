#!/usr/bin/env python3
"""Native measured recorder drift proof. No external music or audio content.
Usage: python ltc_recorder_conform_proof.py KIMO-MCP NEW-OUTPUT-DIR
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from mcp_client import Kimo, KimoError

SR = 48000
RN = 30000
RD = 1001
SNUM, SDEN = 10008, 10000
ORIGIN = 172800000
PHASE = 137
WORDS = 360


def increment(tc):
    h, m, s, f = tc
    f += 1
    if f == 30:
        f = 0
        s += 1
        if s == 60:
            s = 0
            m += 1
            if m == 60:
                m = 0
                h = (h+1)%24
            if m%10:
                f = 2
    return h, m, s, f


def bmc():
    # Independent forward SMPTE drop-frame BCD/sync author. Source sample
    # transitions are computed as exact rationals with one rounding.
    def at(half):
        n = half*SR*RD*SNUM
        d = RN*160*SDEN
        return PHASE+(n+d//2)//d
    edges=[]; words={}
    tc=(0,0,59,20)
    for i in range(WORDS):
        h,m,s,f=tc
        label=f"{h:02}:{m:02}:{s:02};{f:02}"
        words[label]=at(i*160)
        bits=[0]*80
        for pos,n,v in [(0,4,f%10),(8,2,f//10),(16,4,s%10),(24,3,s//10),
                         (32,4,m%10),(40,3,m//10),(48,4,h%10),(56,2,h//10)]:
            bits[pos:pos+n]=[(v>>j)&1 for j in range(n)]
        bits[10]=1
        bits[64:]=[0,0,1,1,1,1,1,1,1,1,1,1,1,1,0,1]
        if sum(1-v for v in bits)%2:
            bits[27]=1
        for j,v in enumerate(bits):
            edges.append(at(i*160+j*2))
            if v: edges.append(at(i*160+j*2+1))
        tc=increment(tc)
    end=at(WORDS*160)
    edges.append(end)
    x=np.arange(end+240,dtype=np.int64)
    # Digital clean LTC with independently exact integer edge positions.
    e=np.searchsorted(np.asarray(edges),x,side="right")
    ltc=np.where((x>=PHASE)&(x<end),np.where(e%2,14500,-14500),0)
    return ltc.astype(np.int32)*256,words


def signal(x):
    t=x.astype(np.float64)/SR/(SNUM/SDEN)
    return .32*np.sin(2*np.pi*997*t)+.13*np.cos(2*np.pi*16300*t)


def chunk(name,data):
    return name+struct.pack("<I",len(data))+data+(b"\x00" if len(data)%2 else b"")


def make_bwf(path,ltc):
    x=np.arange(len(ltc),dtype=np.float64)
    even=2*np.rint(signal(x)*4194304).astype(np.int32)
    pcm=np.stack([even,ltc,-even//2],axis=1)
    b=pcm.reshape(-1).astype("<i4").view(np.uint8).reshape(-1,4)[:,:3].tobytes()
    fmt=struct.pack("<HHIIHHHHI",65534,3,SR,SR*9,9,24,22,24,0)
    fmt+=bytes([1,0,0,0,0,0,0x10,0,0x80,0,0,0xaa,0,0x38,0x9b,0x71])
    bext=bytearray(602);struct.pack_into("<Q",bext,338,ORIGIN)
    body=b"WAVE"+chunk(b"fmt ",fmt)+chunk(b"bext",bytes(bext))+chunk(b"data",b)
    path.write_bytes(b"RIFF"+struct.pack("<I",len(body))+body)


def chunks(data):
    assert data[:4]==b"RIFF" and data[8:12]==b"WAVE"
    assert struct.unpack_from("<I",data,4)[0]==len(data)-8
    pos=12; c={}
    while pos<len(data):
        name=data[pos:pos+4];size=struct.unpack_from("<I",data,pos+4)[0]
        assert name not in c
        c[name]=data[pos+8:pos+8+size]
        pos+=8+size+(size%2)
    assert pos==len(data)
    return c


def panel(path,nom,residual,corrected,ppm,error,words,input_count,output_count):
    img=Image.new("RGB",(1260,760),"#102138");d=ImageDraw.Draw(img)
    d.text((35,22),"KIMO  |  Measured recorder clock correction",fill="white",font_size=32)
    d.text((35,72),"Actual independently authored drop-frame LTC and native PCM24 BWF; no stock soundtrack.",fill="#bfe2ee",font_size=17)
    for y,title,samples,color,limit in [(150,"Native clock error (samples)",residual,"#f3b87a",max(float(np.max(np.abs(residual))),1.)),
                                        (415,"Corrected clock residual (samples)",corrected,"#62e8ce",2.0)]:
        x0,x1=100,1225; y0,y1=y+46,y+205
        d.text((35,y),title,fill="white",font_size=23)
        d.rectangle((x0,y0,x1,y1),outline="#496277",width=1)
        base=(y0+y1)/2;d.line((x0,base,x1,base),fill="#526e85",width=1)
        for v in [-limit,0,limit]:
            yy=base-v/limit*(y1-y0)/2;d.text((30,int(yy)-8),f"{v:.2f}",fill="#bfe2ee",font_size=13)
        points=[(round(x0+(x1-x0)*float(t)/float(nom[-1])),round(base-float(v)/limit*(y1-y0)/2)) for t,v in zip(nom,samples)]
        d.line(points,fill=color,width=3)
    d.text((35,665),f"Measured drift {ppm:+.3f} ppm / {words} verified words / {input_count:,} to {output_count:,} sample frames",fill="white",font_size=21)
    d.text((35,705),f"Independent analytic PCM maximum absolute error {error:.3g}; original BWF TimeReference exact; two-channel phase retained.",fill="#8fe4db",font_size=16)
    img.save(path)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path);p.add_argument("output",type=Path);a=p.parse_args()
    out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    ltc,authored=bmc()
    src=out/"recorder-original.wav";make_bwf(src,ltc);source=src.read_bytes();source_sha=hashlib.sha256(source).hexdigest()
    os.environ.update(KIMO_OBSERVE="off",KIMO_INLINE_IMAGES="0");os.environ.setdefault("KIMO_MEM_MB","512")
    exe=a.binary.resolve()
    with Kimo(exe=str(exe),timeout=240) as k:
        c=k.call;c("new_project",width=64,height=64,fps=RN/RD)
        asset=c("import_media",path=str(src))["asset_id"]
        c("pin_original_media",asset_ids=[asset])
        req=dict(asset_id=asset,ltc_channel=1,program_channels=[2,0],fps_num=RN,fps_den=RD,drop_frame=True)
        plan=c("plan_ltc_recorder_conform",**req)
        words=plan["measured_codewords"]
        starts=np.asarray([w["codeword_start_sample"] for w in words],dtype=np.int64)
        assert len(starts)>=WORDS-4 and all(w["codeword_start_sample"]==authored[w["label"]] for w in words)
        labels=[w["label"] for w in words]
        assert labels[labels.index("00:00:59;29")+1]=="00:01:00;02"
        assert "00:01:00;00" not in labels and "00:01:00;01" not in labels
        clock=plan["sample_clock"];ppm=clock["measured_drift_ppm"]
        assert abs(ppm-800)<4
        dst=out/"canonical"
        try:c("export_ltc_recorder_conform",**(req|dict(program_channels=[0,2])),output_dir=str(dst),expected_plan_sha256=plan["plan_sha256"])
        except KimoError as e:assert "stale" in str(e)
        else:raise AssertionError("changed plan accepted")
        assert not dst.exists()
        result=c("export_ltc_recorder_conform",**req,output_dir=str(dst),expected_plan_sha256=plan["plan_sha256"])
        assert result["published"]
        assert src.read_bytes()==source
        try:c("export_ltc_recorder_conform",**req,output_dir=str(dst),expected_plan_sha256=plan["plan_sha256"])
        except KimoError as e:assert "exists" in str(e)
        else:raise AssertionError("existing package accepted")
    manifest=json.loads((dst/"clock-report.json").read_bytes())
    data=(dst/"conformed.wav").read_bytes();f=chunks(data)
    assert struct.unpack_from("<HHI",f[b"fmt "])==(3,2,SR)
    assert struct.unpack_from("<Q",f[b"bext"],338)[0]==ORIGIN
    count=struct.unpack("<I",f[b"fact"])[0]
    pcm=np.frombuffer(f[b"data"],dtype="<f4").reshape(-1,2)
    assert len(pcm)==count==clock["output_frames"]
    assert np.array_equal(pcm[:,0],-.5*pcm[:,1])
    ratio=clock["numerator"]/clock["denominator"]
    nominal=np.arange(len(words))*SR*RD/RN
    source_residual=starts-starts[0]-nominal
    corrected=(starts-starts[0])/ratio-nominal
    oracle=signal(np.arange(count,dtype=np.float64)*ratio)
    error=float(np.max(np.abs(pcm[100:-100,1]-oracle[100:-100])))
    assert error<4e-5 and np.max(np.abs(corrected))<2.01
    assert hashlib.sha256(data).hexdigest()==manifest["output"]["sha256"]
    # Independently open WAVE in an external decoder, without reinterpretation.
    q=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_entries","stream=codec_name,sample_rate,channels:format_tags=time_reference","-of","json",str(dst/"conformed.wav")]))
    assert q["streams"][0]["codec_name"]=="pcm_f32le" and int(q["streams"][0]["sample_rate"])==SR and q["streams"][0]["channels"]==2
    assert int(q["format"]["tags"]["time_reference"])==ORIGIN
    panel(out/"measured-ltc-correction.png",nominal,source_residual,corrected,ppm,error,len(words),len(ltc),count)
    proof=dict(passed=True,binary_sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),source_sha256=source_sha,
        measured_words=len(words),measured_drift_ppm=ppm,native_max_relative_clock_error_samples=float(np.max(np.abs(source_residual))),
        corrected_max_relative_clock_error_samples=float(np.max(np.abs(corrected))),max_independent_pcm_error=error,
        exact_shared_channel_phase=True,bwf_time_reference=ORIGIN,input_frames=len(ltc),output_frames=count,
        stale_and_existing_refused=True,original_unchanged=True)
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps(proof))

if __name__=="__main__":
    main()

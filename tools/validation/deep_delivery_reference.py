#!/usr/bin/env python3
"""Independent OpenEXR SDK3.5.5 proof of actual native deep shot delivery.
Raw counts and channel planes, exact compressed standard IDManifest, selected
original sample words, changed backing recomposites and ordinary native replay.
"""
import argparse
from fractions import Fraction
import hashlib
import json
from pathlib import Path
import shutil
import sys
import struct
import numpy as np
import OpenEXR as exr

from chromatic_object_grade_reference import (
    FIX as GRADE_FIX, FIRST, W,H, ROOT, optical, rec, write,
    request as grade_request, compare, TOOL as FINISH
)
from chromatic_finish_reference import read_beauty, read_rgb, write_background
from deep_object_sequence_reference import SELECTION, sha, replay

TOOL="grade_verified_deep_delivery_sequence"
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/deep_delivery"
GAIN=(2.,.5,4.)
def raw_attrs(path):
    result={}
    with path.open("rb") as f:
        assert f.read(4)==b"\x76\x2f\x31\x01"
        version=struct.unpack("<I",f.read(4))[0];assert version&0x800 and not version&0x1000
        def token():
            val=bytearray()
            while True:
                b=f.read(1)
                assert b
                if b==b"\0":return bytes(val)
                val.extend(b);assert len(val)<4096
        while True:
            k=token()
            if not k:return result
            t=token();n=struct.unpack("<I",f.read(4))[0];assert n<16<<20
            result[k]=(t,f.read(n))
def load(path):
    with exr.File(str(path),separate_channels=True) as f:
        hdr=f.header()
        assert hdr["type"] in (exr.deepscanline,exr.deeptile)
        ch=f.channels()
        spec={n:(c.type(),c.pLinear,c.xSampling,c.ySampling) for n,c in ch.items()}
        vals={n:c.pixels.copy() for n,c in ch.items()}
        g=hdr["idManifest"][0]
        selected={entry.id() for entry in g if dict(zip(g.getComponents(),entry.text())) in SELECTION}
        return spec,vals,selected
def dtype(kind):
    return {exr.UINT:"<u4",exr.HALF:"<f2",exr.FLOAT:"<f4"}[kind]
def rgba_native(arr):
    return np.asarray(arr,dtype="<f4")
def bits(arr,kind):
    return np.asarray(arr,dtype=dtype(kind)).tobytes()
def proof(spec,pixels,selected):
    counts=hashlib.sha256();planes={n:hashlib.sha256() for n in spec}
    yes=hashlib.sha256();no=hashlib.sha256();total=picked=0
    for i,alpha in enumerate(pixels["A"].flat):
        n=0 if alpha is None else len(alpha)
        counts.update(struct.pack("<I",n));total+=n
        if not n:continue
        for ch,h in planes.items():h.update(bits(pixels[ch].flat[i],spec[ch][0]))
        low=pixels["objectid0"].flat[i] if "objectid0" in pixels else pixels["objectid"].flat[i]
        high=pixels["objectid1"].flat[i] if "objectid1" in pixels else [0]*n
        for j,(l,h) in enumerate(zip(low,high)):
            pick=(int(l)|(int(h)<<32)) in selected;picked+=int(pick)
            (yes if pick else no).update(b"".join(bits(pixels[c].flat[i][j],exr.FLOAT) for c in "RGB"))
    return dict(pixel_sample_counts_u32le_sha256=counts.hexdigest(),native_planes_sha256={n:h.hexdigest() for n,h in planes.items()},
                selected_rgb_bytes_sha256=yes.hexdigest(),unselected_rgb_bytes_sha256=no.hexdigest(),sample_records=total,selected_records=picked)
def transform(path,gain):
    spec,pixels,selected=load(path);after={n:a.copy() for n,a in pixels.items()}
    original=proof(spec,pixels,selected)
    for i,p in enumerate(pixels["A"].flat):
        if p is None:continue
        low=pixels["objectid0"].flat[i] if "objectid0" in pixels else pixels["objectid"].flat[i]
        high=pixels["objectid1"].flat[i] if "objectid1" in pixels else [0]*len(p)
        mask=np.array([(int(l)|(int(h)<<32)) in selected for l,h in zip(low,high)])
        for c,g in zip("RGB",gain):
            v=rgba_native(pixels[c].flat[i]).copy()
            with np.errstate(over="ignore"):v[mask]=(v[mask].astype(np.float64)*float(np.float32(g))).astype(np.float32)
            if not np.isfinite(v).all():raise OverflowError("expected finite native RGB")
            after[c].flat[i]=v
    return spec,after,selected,original,proof(spec,after,selected)
def downstream(expected,background):
    _,a,selected,_,_=expected
    rgb=read_rgb(background)[0].reshape(-1,3)
    out=[]
    names=("Z","ZBack","AR","AG","AB","A","R","G","B")
    for i,v in enumerate(a["A"].flat):
        points=[]
        if v is not None:
            for j in range(len(v)):
                vals=[float(a[c].flat[i][j]) for c in names]
                low=int(a["objectid0"].flat[i][j]) if "objectid0" in a else int(a["objectid"].flat[i][j])
                high=int(a["objectid1"].flat[i][j]) if "objectid1" in a else 0
                points.append((*vals,(low|high<<32) in selected))
        out.append(optical(points,rgb[i],(1.,1.,1.)))
    return np.array(out,np.float32).reshape(*a["A"].shape,4)
def request(src,out,w=W,h=H,gain=GAIN,tile=None,compression="zips",single=False):
    q=grade_request(src,[None]*len(src),out,w,h,gain,single)
    q["compression"]=compression
    if tile:q["tile_size"]=tile
    return q
def check_delivery(source,out,r,gain):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert m["schema"]=="kimo.verified-deep-exr-sequence.1" and m==r["package"]["manifest"]
    assert sha(out/"manifest.json")==r["package"]["manifest_sha256"] and sha(out/"provenance.json")==r["package"]["provenance_sha256"] and p==r["proof"]
    expect=[];all_words=0
    for src,row,report in zip(source,m["frames"],p["frames"],strict=True):
        dst=out/row["file"];assert sha(dst)==row["sha256"] and dst.stat().st_size==row["bytes"]
        e=transform(src,gain);spec,values,selected,original,want=e
        outspec,outvals,oi=load(dst);assert spec==outspec and selected==oi
        actual=proof(outspec,outvals,oi)
        assert original==report["original_raw"] and want==report["expected_edited_raw"]==report["reopened_edited_raw"]==actual
        for name in spec:
            for a,b in zip(values[name].flat,outvals[name].flat,strict=True):
                if a is None:assert b is None or not len(b)
                else:
                    assert len(a)==len(b) and bits(a,spec[name][0])==bits(b,spec[name][0]),(name,a,b)
                    all_words+=len(a)
        attrs=raw_attrs(src);outattrs=raw_attrs(dst);assert attrs[b"idManifest"]==outattrs[b"idManifest"]
        assert hashlib.sha256(attrs[b"idManifest"][1]).hexdigest()==report["id_manifest_original_compressed_attribute_sha256"]
        for k in (b"channels",b"chromaticities",b"colorInteropID",b"whiteLuminance",b"adoptedNeutral",b"framesPerSecond",b"kimoAlphaMode",b"kimoDeepChromatic",b"kimoPlateFrame",b"kimoPlateRateNum",b"kimoPlateRateDen"):
            if k in attrs:assert attrs[k]==outattrs[k],k
        for k,h in original["native_planes_sha256"].items():
            if k not in "RGB":assert actual["native_planes_sha256"][k]==h
        assert original["unselected_rgb_bytes_sha256"]==actual["unselected_rgb_bytes_sha256"]
        expect.append(e)
    return [out/f["file"] for f in m["frames"]],expect,all_words
def alternate_background(original,path,frame):
    # Different independent backdrop, intentionally signed/high HDR to
    # expose spectral residuals; not an alternate version of the deep plate.
    rgb=read_rgb(original)[0]
    b=np.empty_like(rgb);b[:,:,0]=rgb[:,:,2]*2.+.25;b[:,:,1]=rgb[:,:,0]*-.5;b[:,:,2]=rgb[:,:,1]*.125
    write_background(path,b,np.ones(b.shape[:2],np.float32),attrs=dict(kimoPlateFrame=frame))
def composite(call,sources,expected,backs,out,w,h):
    r=call(FINISH,**grade_request(sources,backs,out,w,h,(1.,1.,1.)))
    exact=[downstream(e,b) for e,b in zip(expected,backs)]
    return r,*compare(r,out,exact)
def generate(out):
    out.mkdir(parents=True,exist_ok=True)
    x=float(np.finfo(np.float32).max)
    write(out/"overflow.exr",[[rec(1,1,(1.,1.,1.,1.),(x,1.,1.),0)]]+[[] for _ in range(W*H-1)])
    # Native subnormal, negative zero, nearest-even and signed HDR products.
    ulp=float(np.nextafter(np.float32(1),np.float32(2)));tiny=float(np.nextafter(np.float32(0),np.float32(1)))
    grid=[[rec(1,1,(1.,1.,1.,1.),(0.,0.,0.),1),rec(2,2,(0.,0.,0.,0.),(ulp,-0.,tiny),0)],
          [rec(2,2,(.5,.25,.125,.75),(2**-125,-tiny,-0.),2),rec(1,1,(.5,.5,.5,.5),(-0.,2**100,-2**100),1)],
          [rec(1,1,(0.,0.,0.,0.),(tiny,-tiny,2**103),2)]]
    write(out/"native-round.exr",[grid[i%3] for i in range(W*H)])
    # Native HALF RGB is legal for other optical routes but this delivery
    # deliberately preserves F32 beauty precision without promoting storage.
    with exr.File(str(GRADE_FIX/"deep-0.exr"),separate_channels=True) as f:
        head=f.header();channels=f.channels()
        r=channels["R"].pixels.copy()
        for i,v in enumerate(r.flat):
            if v is not None:r.flat[i]=v.astype(np.float16)
        channels["R"]=exr.Channel("R",r,1,1,False)
        exr.File(head,channels).write(str(out/"half-rgb.exr"))
    invalid=[[rec(2,1,(1.,1.,1.,1.),(1.,1.,1.),0)]]+[[] for _ in range(W*H-1)]
    write(out/"reversed-depth.exr",invalid)
    invalid=[[rec(1,1,(.5,1.125,.5,.5),(1.,1.,1.),0)]]+[[] for _ in range(W*H-1)]
    write(out/"bad-opacity.exr",invalid)
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[GRADE_FIX/"deep-0.exr",GRADE_FIX/"deep-1.exr"];backs=[GRADE_FIX/"back-0.exr",GRADE_FIX/"back-1.exr"]
    original={x:sha(x) for x in src+backs}
    target=out/"actual-deep-shot";r=call(TOOL,**request(src,target,tile=[5,3]))
    delivered,expected,raw_count=check_delivery(src,target,r,GAIN)
    alt=[]
    for i,b in enumerate(backs):
        p=out/f"alternate-back-{i}.exr";alternate_background(b,p,FIRST+i);alt.append(p)
    a,x,as_=composite(call,delivered,expected,backs,out/"finish-A",W,H)
    b,y,bs_=composite(call,delivered,expected,alt,out/"finish-B",W,H)
    assert any(np.any(i!=j) for i,j in zip(x,y))
    replay_words=replay(call,out/"finish-B",b,y,out,W,H)
    # Same original sample can be selected yet fully hidden in source view.
    # Direct SDK comparison above includes EVERY sample, not only visible.
    special=FIX/"native-round.exr";sr=out/"rational-round"
    special_gain=(1.5,.5,.5);s=call(TOOL,**request([special],sr,gain=special_gain,compression="none"))
    _,_,special_words=check_delivery([special],sr,s,special_gain)
    for label,tile,compression in [("zips-scan",None,"zips"),("none-tile",[5,3],"none")]:
        other=out/label;rr=call(TOOL,**request([special],other,gain=special_gain,tile=tile,compression=compression))
        _,_,n=check_delivery([special],other,rr,special_gain)
        assert n==special_words
    prior=sha(target/"manifest.json");neg=[];project=call("get_project");history=call("history_list")
    candidates=[("no-clobber",request(src,target),"exists"),
                ("late-remap",request([src[0],GRADE_FIX/"remap.exr"],out/"remap"),"semantics changed"),
                ("float-overflow",request([FIX/"overflow.exr"],out/"overflow"),"finite FLOAT storage"),
                ("native-half-rgb",request([FIX/"half-rgb.exr"],out/"half"),"original FLOAT RGB"),
                ("invalid-depth-order",request([FIX/"reversed-depth.exr"],out/"reversed-depth"),"ZBack >= Z"),
                ("invalid-component-opacity",request([FIX/"bad-opacity.exr"],out/"bad-opacity"),"opacity outside")]
    for label,edit,needle in [
        ("bad-source-hash",lambda q:q["frames"][-1].update(sha256="0"*64),"SHA256"),
        ("backdrop",lambda q:q["frames"][0].update(opaque_background=dict(path=str(backs[0]),bytes=backs[0].stat().st_size,sha256=sha(backs[0]))),"backdrop"),
        ("partial-name",lambda q:q.update(selection=[{"asset":"hero"}]),"every exact component"),
        ("wrong-size",lambda q:q["frames"][0].update(bytes=8),"aggregate reviewed deep source"),
    ]:
        q=request(src,out/label);edit(q);candidates.append((label,q,needle))
    for label,q,needle in candidates:
        try:call(TOOL,**q)
        except RuntimeError as e:assert needle in str(e),(label,e);neg.append(label)
        else:raise AssertionError(label)
        assert call("get_project")==project and call("history_list")==history
        if label!="no-clobber":assert not Path(q["output_dir"]).exists()
    assert prior==sha(target/"manifest.json") and not list(out.glob(".kimo-deep-delivery-*"))
    assert all(sha(p)==h for p,h in original.items())
    metrics=dict(sdk=exr.__version__,all_native_sample_words_exact=raw_count,native_round_and_hidden_words_exact=special_words,
        alternate_backing_A=as_,alternate_backing_B=bs_,exact_timeline_replay_words=replay_words,negative_transactions=neg)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipt.json").write_text(json.dumps(r,indent=2))
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

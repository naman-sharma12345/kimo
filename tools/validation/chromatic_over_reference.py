#!/usr/bin/env python3
"""Official OpenEXR independently authored tagged flat chromatic OVER fixtures.
Usage:
  python chromatic_over_reference.py --generate FIXTURE_DIRECTORY
  python chromatic_over_reference.py --mcp /path/kimo-mcp --out NEW_DIRECTORY
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import sys

import numpy as np
import OpenEXR as exr

ROOT=Path(__file__).resolve().parents[2]
FIXTURES=ROOT/"crates/kimo-core/tests/fixtures/deep"
NAMES=["A","AB","AG","AR","B","G","R"]
MAX=float(np.finfo(np.float32).max)
# [R G B A AR AG AB], 6 columns; independent alpha and signed HDR.
FRONT=[
 [0,0,0,.5,.75,.25,0],
 [0.2,-.4,2,.25,.5,.125,.75],
 [MAX,0,0,0,0,0,0],
 [0,0,0,1e-35,1e-30,2e-30,3e-30],
 [1,2,3,1,1,1,1],
 [-1,.5,2,.125,.75,0,.25],
]
MIDDLE=[
 [1,2,3,.25,.5,.5,.5],
 [1,0,-1,.5,.125,.75,.5],
 [1,0,0,0,0,0,0],
 [0,0,0,2e-35,2e-30,3e-30,4e-30],
 [MAX/4,MAX/4,-MAX/4,0,0,0,0],
 [2,-.75,.25,.75,0,.25,.5],
]
BACK=[
 [4,8,16,1,1,1,1],
 [-2,1,.5,.125,.25,.5,.25],
 [-MAX,0,0,0,0,0,0],
 [0,0,0,3e-35,3e-30,4e-30,5e-30],
 [MAX/4,MAX/4,MAX/4,0,0,0,0],
 [1,4,8,.5,.5,.125,0],
]
COLORS=["R","G","B","A","AR","AG","AB"]
DATA=((-2,3),(3,4));DISPLAY=((-3,2),(4,5))
PROFILE="component_associated_scene_linear_v1"
TAGS={"colorInteropID":"lin_rec709_scene","ocioColorSpace":"Linear Rec.709",
      "chromaticities":(.640,.330,.300,.600,.150,.060,.3127,.3290),
      "whiteLuminance":100.,"adoptedNeutral":np.array([.3127,.3290],np.float32),
      "worldToCamera":np.eye(4,dtype=np.float32),
      "kimoDeepChromatic":PROFILE,"kimoAlphaMode":"component_associated"}


def header():
    return dict(TAGS,type=exr.scanlineimage,compression=exr.NO_COMPRESSION,
                dataWindow=tuple(np.array(v,np.int32) for v in DATA),
                displayWindow=tuple(np.array(v,np.int32) for v in DISPLAY))


def data(rows):
    a=np.asarray(rows,dtype=np.float32)
    return {n:np.stack([a[:,i],a[::-1,i]]) for i,n in enumerate(COLORS)}


def write(path,values,attrs=None,flag=None):
    chans={n:exr.Channel(n,v.copy(),1,1,n.startswith("A") if flag!=n else not n.startswith("A")) for n,v in values.items()}
    exr.File(header() if attrs is None else attrs,chans).write(str(path))


def generate(directory):
    for name,rows in (("front",FRONT),("middle",MIDDLE),("back",BACK)):
        write(directory/f"chromatic_over_{name}.exr",data(rows))


def read(path):
    with exr.File(str(path),separate_channels=True) as f:
        h=dict(f.header())
        values={n:c.pixels.copy() for n,c in f.channels().items()}
        assert set(values)==set(NAMES)
        for n,c in f.channels().items():
            assert c.type()==exr.FLOAT and c.pLinear==n.startswith("A")
        return h,values


def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()


def attrs_raw(path):
    d=path.read_bytes();p=8;a={}
    while d[p]:
        n=d.index(0,p);name=d[p:n];p=n+1;n=d.index(0,p);ty=d[p:n];p=n+1
        size=struct.unpack_from("<I",d,p)[0];p+=4
        a[name]=(ty,d[p:p+size]);p+=size
    return a,p+1


def oracle(plates):
    # Independent Python math.fsum front-to-back expansion, rather than the
    # native endpoint sweep or its compensated accumulator implementation.
    out={}
    for n in NAMES:
        alpha=n if n.startswith("A") else "A"+n
        values=[]
        for y in range(plates[0][n].shape[0]):
            row=[]
            for x in range(plates[0][n].shape[1]):
                terms=[]
                for i,p in enumerate(plates):
                    transmission=math.prod(1-float(q[alpha][y,x]) for q in plates[:i])
                    terms.append(transmission*float(p[n][y,x]))
                row.append(math.fsum(terms))
            values.append(row)
        out[n]=np.asarray(values,dtype=np.float32)
    return out


def verify(path,ordered):
    _,actual=read(path)
    original=[read(p)[1] for p in ordered]
    expected=oracle(original)
    for n in NAMES:np.testing.assert_array_equal(actual[n],expected[n])
    reference=attrs_raw(ordered[0])[0];have=attrs_raw(path)[0]
    keys=[b"colorInteropID",b"ocioColorSpace",b"chromaticities",b"whiteLuminance",b"adoptedNeutral",
          b"worldToCamera",b"displayWindow",b"dataWindow",b"pixelAspectRatio",b"screenWindowWidth",
          b"screenWindowCenter",b"kimoDeepChromatic",b"kimoAlphaMode"]
    assert all(have[k]==reference[k] for k in keys)
    return actual


def run(call,out,source_directory=FIXTURES,with_flat_guard=True):
    out.mkdir(parents=True,exist_ok=False)
    sources=[source_directory/f"chromatic_over_{n}.exr" for n in ("front","middle","back")]
    before=[s.read_bytes() for s in sources]
    log=[]
    def req(ordered,path,**kwargs):
        return dict(plates=[dict(source_path=str(s),sha256=sha(s)) for s in ordered],path=str(path),**kwargs)
    def op(name,args,ok=True):
        try:r=call(name,**args)
        except RuntimeError as e:
            assert not ok,e;log.append(dict(op=name,args=args,error=str(e)));return None
        assert ok,(args,r);log.append(dict(op=name,args=args,result=r));return r
    fwd=out/"front_to_back.exr";rev=out/"back_to_front.exr"
    for target,order in [(fwd,sources),(rev,sources[::-1])]:
        r=op("composite_chromatic_exr",req(order,target))
        assert r["sha256"]==sha(target) and r["input_consumed_bytes_and_final_full_sha_verified"]
        assert not r["standard_scalar_rgba_over_compatible"]
        assert r["bytes"]==target.stat().st_size
        v=verify(target,order)
        assert v["R"][0,2]==1. and v["A"][0,3]>0 and v["AR"][0,3]>0
    assert read(fwd)[1]["R"][0,0]==.75 and read(rev)[1]["R"][0,0]==4.
    # Verified output is a reusable component-alpha plate, not a scalar RGBA
    # conversion. Chain an actual prior result without changing its tags.
    # Choose an opaque front from existing sources to avoid intentional
    # signed-HDR overflow in the repeated transparent cancellation pixel.
    chained=out/"chained.exr"
    order=[sources[0],fwd]
    # At the cancellation pixel this produces MAX+1, which is exactly
    # representable as MAX after final FLOAT rounding; oracle handles it.
    r=op("composite_chromatic_exr",req(order,chained));verify(chained,order)
    assert r["sha256"]==sha(chained)
    prior=out/"existing.exr";prior.write_bytes(b"existing prior master")
    negatives=[]
    negatives.append(req(sources,prior))
    q=req(sources,out/"wrong_hash.exr");q["plates"][0]["sha256"]="0"*64;negatives.append(q)
    negatives.append(req(sources[:1],out/"too_few.exr"))
    negatives.append(req([sources[0]]*9,out/"too_many.exr"))
    negatives.append(req(sources,sources[0]))
    for name,change in [
        ("missing_marker",lambda h,v:h.pop("kimoDeepChromatic")),
        ("scalar_tag",lambda h,v:h.update(kimoAlphaMode="associated")),
        ("missing_channel",lambda h,v:v.pop("AR")),
        ("extra_channel",lambda h,v:v.update(Z=v["A"].copy())),
        ("uint_channel",lambda h,v:v.update(AR=v["AR"].astype(np.uint32))),
        ("half_channel",lambda h,v:v.update(AG=v["AG"].astype(np.float16))),
        ("bad_alpha",lambda h,v:v["AB"].__setitem__((0,4),1.5)),
        ("nonfinite_hidden",lambda h,v:v["B"].__setitem__((0,4),np.nan)),
        ("missing_basis",lambda h,v:h.pop("colorInteropID")),
        ("conflicting_color",lambda h,v:h.update(colorInteropID="lin_ap1_scene")),
        ("metadata_mismatch",lambda h,v:h.update(whiteLuminance=120.)),
        ("registration_mismatch",lambda h,v:h.update(displayWindow=(np.array([-4,2],np.int32),np.array([4,5],np.int32)))),
        ("compressed",lambda h,v:h.update(compression=exr.ZIP_COMPRESSION)),
        ("unknown_custom",lambda h,v:h.update(custom_view="unknown")),
    ]:
        vals=data(MIDDLE);hdr=header();change(hdr,vals)
        p=out/f"{name}.exr";write(p,vals,hdr)
        negatives.append(req([sources[0],p,sources[2]],out/f"reject-{name}.exr"))
    p=out/"incorrect_pLinear.exr";write(p,data(MIDDLE),flag="AR")
    negatives.append(req([sources[0],p],out/"reject-pLinear.exr"))
    for name,change in [
        ("bad_offset",lambda b,p:struct.pack_into("<Q",b,p,8)),
        ("trailing_data",lambda b,p:b.extend(b"junk")),
    ]:
        p=out/f"{name}.exr";b=bytearray(before[1]);change(b,attrs_raw(sources[1])[1]);p.write_bytes(b)
        negatives.append(req([sources[0],p],out/f"reject-{name}.exr"))
    # Intentional overflow: two exposed f32::MAX emission values must not
    # clip, even though both individual file values are finite.
    negatives.append(req([sources[0],sources[0]],out/"reject-overflow.exr"))
    # Same-size, same-mtime replacement after a successful use. A cached
    # hash is insufficient, even though claimed digest and path still agree.
    p=out/"same_stat.exr";p.write_bytes(before[0]);st=p.stat()
    warm=out/"warm.exr";q=req([p,sources[1],sources[2]],warm);op("composite_chromatic_exr",q)
    changed=bytearray(before[0]);changed[-1]^=1;p.write_bytes(changed)
    os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    assert p.stat().st_size==st.st_size and p.stat().st_mtime_ns==st.st_mtime_ns
    q["path"]=str(out/"reject-same-stat.exr");negatives.append(q)
    for bad in negatives:
        path=Path(bad["path"]);old=path.read_bytes() if path.exists() else None
        op("composite_chromatic_exr",bad,False)
        assert (path.read_bytes() if path.exists() else None)==old
    assert prior.read_bytes()==b"existing prior master"
    assert [p.read_bytes() for p in sources]==before
    # The scalar extraction guard must still reject the output of this handoff.
    if with_flat_guard:
        scalar=out/"reject-scalar.exr"
        op("extract_exr_channels",dict(source_path=str(fwd),path=str(scalar),part_index=0,
            channels=dict(r="R",g="G",b="B",a="A"),domain="color",alpha_mode="straight"),False)
        assert not scalar.exists()
    rec=dict(sdk=exr.__version__,accepted=sum("result" in v for v in log),refused=sum("error" in v for v in log),
             analytical_channel_pixels=3*6*2*7,exact_f32=True,metadata_exact=True,same_stat_replacement_refused=True,scalar_guard_verified=with_flat_guard)
    (out/"calls.json").write_text(json.dumps(log,indent=2));(out/"evidence.json").write_text(json.dumps(rec,indent=2))
    return rec


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path)
    p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:
            print(json.dumps(run(k.call,a.out.resolve()),indent=2))

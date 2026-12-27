#!/usr/bin/env python3
"""Independent OpenEXR SDK + Beer–Lambert interval oracle for reviewed
multi-plate component-alpha optical overlap. No native/intermediate tidy
write is used by the oracle.

python chromatic_stack_reference.py --generate FIXTURE_DIR
python chromatic_stack_reference.py --mcp KIMO_MCP --out NEW_DIR
"""
import argparse
import json
import math
import os
import struct
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr

from chromatic_deep_merge import (
    FIXTURES, ROOT, W, H, NAMES, ALPHA, MAX, TINY, DTYPES, PROFILE,
    ASSOCIATION, sha, attrs, make, write, read,
)
MODEL="homogeneous_optical_depth"
POINTS="simultaneous_optical_samples"
P=[
    [
        [(1,5,1,.5,.25,.5,.75,.25,.125)],
        [(1,1,2,1,.25,.25,1,.125,.25)],
        [(3,3,-MAX,0,0,0,0,0,0)],[],
        [(1,5,2,1,.25,.25,1,.25,.5)],
        [(1,3,.125,0,.25,TINY,TINY,0,TINY)],
        [(2,2,.25,-.5,.5,0,0,0,0)],
        [(1,3,.5,.25,.5,.5,.25,.125,.5)],[],[],[],[]
    ],
    [
        [(2,6,.5,1,.75,.25,.25,.75,.5)],
        [(1,1,4,.25,1,.5,1,.25,1)],
        [(1,1,MAX,0,0,0,0,0,0)],[],
        [(1,5,4,.5,.75,.5,1,.5,.25)],
        [(2,4,.25,.5,.125,0,0,0,0)],
        [(1,1,.5,.25,1,1,1,1,1)],
        [(2,4,.5,.5,.25,.25,.75,.25,.125)],[],[],[],[]
    ],
    [
        [(7,7,.25,.75,.5,1,1,1,1),(3,3,.25,-.125,.5,.125,.25,.5,.125)],
        [(1,1,8,.5,.75,.125,.5,1,1)],
        [(2,2,1,0,0,0,0,0,0)],[],
        [(3,3,.5,.125,.25,.125,.125,.25,0)],
        [(2.5,2.5,.25,.125,.25,TINY,TINY,0,TINY)],
        [(3,3,-.125,.25,.5,0,0,0,0)],
        [(4,4,1,1,1,.5,.5,.5,.5)],[],[],[],[(1,1,0,.25,.5,.25,0,.5,0)]
    ],
]
ORDER=("A","AB","AG","AR","B","G","R")
META=[b"dataWindow",b"displayWindow",b"colorInteropID",b"ocioColorSpace",b"chromaticities",
      b"adoptedNeutral",b"whiteLuminance",b"worldToCamera",b"pixelAspectRatio",b"screenWindowWidth",b"screenWindowCenter"]
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    for i,grid in enumerate(P):
        h,c=make(grid,exr.NO_COMPRESSION if i==0 else exr.ZIPS_COMPRESSION)
        write(folder/f"chromatic_stack_{i}.exr",h,c)

def source_pixels(paths):
    sources=[read(p)[1] for p in paths]
    result=[]
    for i in range(W*H):
        records=[]
        for src in sources:
            if src["Z"][0].flat[i] is None:continue
            for j in range(len(src["Z"][0].flat[i])):
                records.append(tuple(float(src[n][0].flat[i][j]) for n in NAMES))
        result.append(records)
    return result

def optical_bin(samples,fractions,alpha_ix,color_ix):
    """Independent homogeneous-medium integral on one segment or point group.

    Derivation: a homogeneous original interval gives transmission exp(-tau).
    Over a fraction f, tau_f = tau*f; the source term integrates to
    C*(tau/a)*f*(1-exp(-sum tau_f))/sum tau_f. For zero extinction it
    reduces continuously to C*f. Exactly opaque concurrent records use the
    explicitly declared equal-weight opaque limit, independently per color.
    """
    if not samples:return 0.,0.,1.
    a=[s[alpha_ix] for s in samples]
    c=[s[color_ix] if color_ix is not None else 0. for s in samples]
    opaque=[c_i for a_i,c_i in zip(a,c) if a_i==1.]
    if opaque:return math.fsum(opaque)/len(opaque),1.,0.
    taus=[-math.log1p(-a_i) for a_i in a]
    total=math.fsum(t*f for t,f in zip(taus,fractions))
    alpha=-math.expm1(-total)
    source=math.fsum(v*f*(tau/a_i if a_i else 1.) for v,f,tau,a_i in zip(c,fractions,taus,a))
    return source*(alpha/total if total else 1.),alpha,math.exp(-total)

def optical_component(records,alpha_ix,color_ix):
    # O(n * endpoints) brute reference from physical depth intervals, not an
    # implementation of the production sorted active-event container.
    endpoints=sorted({d for r in records for d in r[:2]})
    t=1.;colors=[];alphas=[]
    for i,z in enumerate(endpoints):
        group=[r for r in records if r[0]==z and r[1]==z]
        c,a,tr=optical_bin(group,[1.]*len(group),alpha_ix,color_ix)
        colors.append(t*c);alphas.append(t*a);t*=tr
        if i+1<len(endpoints):
            b=endpoints[i+1]
            active=[r for r in records if r[0]<r[1] and r[0]<=z and r[1]>=b]
            c,a,tr=optical_bin(active,[(b-z)/(r[1]-r[0]) for r in active],alpha_ix,color_ix)
            colors.append(t*c);alphas.append(t*a);t*=tr
    return math.fsum(colors),math.fsum(alphas)

def oracle(paths):
    records=source_pixels(paths)
    vals={n:[] for n in ORDER}
    for pixel in records:
        for a,c in ((5,None),(6,2),(7,3),(8,4)):
            rgb,alpha=optical_component(pixel,a,c)
            vals[NAMES[a]].append(alpha)
            if c is not None:vals[NAMES[c]].append(rgb)
    return {n:np.array(v,np.float32).reshape(H,W) for n,v in vals.items()},records

def check_output(path,expected,source):
    with exr.File(str(path),separate_channels=True) as f:
        assert len(f.parts)==1 and f.header()["type"]==exr.scanlineimage
        assert f.header()["kimoDeepChromatic"]==PROFILE and f.header()["kimoAlphaMode"]=="component_associated"
        assert set(f.channels())==set(ORDER)
        maximum=0.;exact=0
        for n,want in expected.items():
            c=f.channels()[n];actual=c.pixels
            assert c.type()==exr.FLOAT and c.pLinear==n.startswith("A")
            np.testing.assert_allclose(actual,want,rtol=2e-7,atol=2e-7)
            maximum=max(maximum,float(np.max(np.abs(actual-want))))
            exact+=int((actual.view(np.uint32)==want.view(np.uint32)).sum())
    a=attrs(path);b=attrs(source);assert all(a[k]==b[k] for k in META)
    return maximum,exact

def run(call,out,fixtures=FIXTURES):
    out.mkdir(parents=True,exist_ok=False)
    sources=[fixtures/f"chromatic_stack_{i}.exr" for i in range(3)]
    before=[p.read_bytes() for p in sources]
    expected,records=oracle(sources)
    input_count=sum(map(len,records))
    assert expected["R"].flat[2]==1. and expected["R"].flat[1]==3.
    assert expected["B"].flat[1]==.875 and expected["G"].flat[1]==.5
    calls=[]
    def req(order,target):
        return dict(plates=[dict(source_path=str(p),sha256=sha(p)) for p in order],path=str(target),
            association=ASSOCIATION,overlap_model=MODEL,coincident_points=POINTS)
    def op(tool,args,ok=True):
        try:r=call(tool,**args)
        except RuntimeError as e:
            assert not ok,e;calls.append(dict(tool=tool,args=args,error=str(e)));return None
        assert ok,(args,r);calls.append(dict(tool=tool,args=args,result=r));return r
    exact=0;worst=0.;out_hash=None
    for i,order in enumerate([sources,sources[::-1],[sources[1],sources[2],sources[0]]]):
        target=out/f"stack_{i}.exr";q=req(order,target)
        r=op("flatten_deep_chromatic_stack",q)
        assert r["sha256"]==sha(target) and r["source_samples"]==input_count
        assert r["reviewed_snapshot_and_final_source_sha_verified"] and r["registered_metadata_preserved"]
        assert not r["standard_scalar_rgba_over_compatible"] and not r["intermediate_flat_or_tidy_rounding"]
        assert r["max_combined_pixel_samples"]==max(map(len,records))
        if out_hash is None:out_hash=r["sha256"]
        else:assert out_hash==r["sha256"]
        err,x=check_output(target,expected,sources[0]);exact+=x;worst=max(worst,err)
    # The prior deep union has a different, intentionally strict contract;
    # these intersects must remain refused rather than silently flattening.
    bad=out/"forbidden_union.exr";q=req(sources,bad)
    q.pop("overlap_model");q["coincident_points"]="preserve_simultaneous_samples"
    op("merge_deep_chromatic",q,False)
    assert not bad.exists()
    scalar=out/"forbidden_scalar.exr"
    op("extract_exr_channels",dict(source_path=str(out/"stack_0.exr"),path=str(scalar),part_index=0,
        channels=dict(r="R",g="G",b="B",a="A"),domain="color",alpha_mode="straight"),False)
    assert not scalar.exists()
    prior=out/"prior.exr";prior.write_bytes(b"old master")
    negatives=[req(sources,prior),req(sources,sources[0]),req(sources[:1],out/"one.exr"),req([sources[0]]*2,out/"duplicate.exr")]
    q=req(sources,out/"bad_hash.exr");q["plates"][0]["sha256"]="0"*64;negatives.append(q)
    for field,badval in [("association","scalar"),("overlap_model","ordered_over"),("coincident_points","first_wins")]:
        q=req(sources,out/f"bad-{field}.exr");q[field]=badval;negatives.append(q)
    for fault in ("bad_alpha","nan_hidden","negative_z","back_before_front","missing_component","uint_component",
                  "half_mismatch","pLinear_mismatch","missing_basis","scalar_tag","unknown_metadata",
                  "camera_mismatch","color_mismatch","extra_aov","different_window"):
        h,c=make(P[1])
        def setval(n,i,value):
            a=c[n].pixels.flat[i].copy();a[0]=value;c[n].pixels.flat[i]=a
        if fault=="bad_alpha":setval("AR",7,1.5)
        elif fault=="nan_hidden":
            # Under the front fully opaque pixel-six point from plate 1,
            # maliciously turn an original farther record's stored color NaN.
            h,c=make(P[2]);setval("B",6,np.nan)
        elif fault=="negative_z":setval("Z",0,-1.)
        elif fault=="back_before_front":setval("ZBack",0,1.)
        elif fault=="missing_component":c.pop("AB")
        elif fault in ("uint_component","half_mismatch","pLinear_mismatch","extra_aov"):
            name="AR";v=np.empty((H,W),object);typ={"uint_component":np.uint32,"half_mismatch":np.float16}.get(fault,np.float32)
            for i,x in enumerate(c[name].pixels.flat):v.flat[i]=None if x is None else x.astype(typ)
            if fault=="extra_aov":name="object.ID"
            c[name]=exr.Channel(name,v,1,1,fault!="pLinear_mismatch")
        elif fault=="missing_basis":h.pop("colorInteropID")
        elif fault=="scalar_tag":h["kimoAlphaMode"]="straight"
        elif fault=="unknown_metadata":h["mysteryTransform"]="unknown"
        elif fault=="camera_mismatch":h["worldToCamera"]=np.eye(4,dtype=np.float32)*2
        elif fault=="color_mismatch":h["whiteLuminance"]=101.
        else:h["displayWindow"]=(np.array([-4,2],np.int32),np.array([W-2,H+3],np.int32))
        bad=out/(fault+".exr");write(bad,h,c)
        negatives.append(req([sources[0],bad,sources[2]],out/("reject-"+fault+".exr")))
    # Each source declares the same invalid metadata, so exact equality
    # alone must not admit semantically invalid camera/color registration.
    for field,ty,value in [(b"screenWindowWidth",b"float",(-1.,)),
                           (b"adoptedNeutral",b"v2f",(0.,.329))]:
        altered=[]
        for i,original in enumerate(before):
            data=bytearray(original);marker=field+b"\0"+ty+b"\0"
            at=data.index(marker)+len(marker)+4
            struct.pack_into("<"+"f"*len(value),data,at,*value)
            dst=out/f"invalid-{field.decode()}-{i}.exr";dst.write_bytes(data);altered.append(dst)
        negatives.append(req(altered,out/f"reject-all-invalid-{field.decode()}.exr"))
    # Aggregate per-pixel limit cannot be escaped by distributing individually
    # valid records among inputs.
    combined=[]
    for i,n in enumerate([2049,2048]):
        grid=[[(1,1,0,0,0,0,0,0,0)]*n]+[[] for _ in range(W*H-1)]
        h,c=make(grid);p=out/f"large-{i}.exr";write(p,h,c);combined.append(p)
    negatives.append(req(combined,out/"combined-pixel-limit.exr"))
    # Finite input can still overflow final FLOAT32: refuse rather than clip.
    overflow=[]
    for i in range(2):
        grid=[[(1+i,1+i,MAX,0,0,0,0,0,0)]]+[[] for _ in range(W*H-1)]
        h,c=make(grid);p=out/f"overflow-{i}.exr";write(p,h,c);overflow.append(p)
    negatives.append(req(overflow,out/"overflow.exr"))
    warm=out/"warm_source.exr";warm.write_bytes(before[1]);stamp=warm.stat()
    q=req([sources[0],warm,sources[2]],out/"warm_stack.exr");op("flatten_deep_chromatic_stack",q)
    changed=bytearray(before[1]);changed[-1]^=1;warm.write_bytes(changed);os.utime(warm,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert warm.stat().st_size==stamp.st_size and warm.stat().st_mtime_ns==stamp.st_mtime_ns
    q["path"]=str(out/"same_stat_rejected.exr");negatives.append(q)
    for bad in negatives:
        dst=Path(bad["path"]);old=dst.read_bytes() if dst.exists() else None
        op("flatten_deep_chromatic_stack",bad,False)
        assert (dst.read_bytes() if dst.exists() else None)==old
    assert [p.read_bytes() for p in sources]==before and prior.read_bytes()==b"old master"
    assert not list(out.glob(".kimo-render-*"))
    rec=dict(sdk=exr.__version__,accepted=sum("result" in x for x in calls),refused=sum("error" in x for x in calls),
        source_samples=input_count,analytical_channel_pixels=3*W*H*7,bit_exact_channel_pixels=exact,
        max_abs_f32_vs_oracle=worst,exact_registered_metadata=True,permutation_identical_file_sha256=out_hash,
        originals_and_prior_unchanged=True,same_stat_replacement_refused=True,private_snapshots_removed=True,
        scalar_guard_verified=True,overlap_union_guard_verified=True)
    (out/"evidence.json").write_text(json.dumps(rec,indent=2));(out/"calls.json").write_text(json.dumps(calls,indent=2))
    return rec

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

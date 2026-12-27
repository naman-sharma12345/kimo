#!/usr/bin/env python3
"""Official OpenEXR SDK sample-union fixture + independent optical oracle.

Generate byte-exact SDK fixtures, run the actual MCP and prove that its deep
output preserves every original (including HALF) optical/depth word, explicit
simultaneous ties, registered metadata, and later flattening.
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
W,H=6,2
NAMES=("Z","ZBack","R","G","B","A","AR","AG","AB")
ALPHA={"A","AR","AG","AB"}
DTYPES={n:np.float16 if n in ("G","AG") else np.float32 for n in NAMES}
MAX=float(np.finfo(np.float32).max)
TINY=float(np.nextafter(np.float32(0),np.float32(1)))
PROFILE="component_associated_scene_linear_v1"
ASSOCIATION="component_associated_scene_linear"
COINCIDENT="preserve_simultaneous_samples"

# Every tuple is (Z, ZBack, R, G, B, A, AR, AG, AB). Source order
# deliberately unsorted, with exact shared edges and simultaneous point ties.
P=[
 [
  [(4,4,.125,.25,-.5,.125,.25,0,.125),(1,2,1,.5,.25,.25,.5,.25,.125)],
  [(0,0,.5,.25,2,.25,.5,.25,0),(-0.,-0.,-.125,-.25,.25,.125,.25,.125,0)],
  [(3,3,-MAX,0,0,0,0,0,0)], [],
  [(2,4,.5,.25,.125,.5,.5,.25,.125)],
  [(1,2,.125,0,.25,TINY,TINY,0,TINY)],
  [],[(1,1,.5,.25,1,1,1,1,1)],[],[],[],[]
 ],
 [
  [(2,2,.25,.5,.75,.5,.25,.5,.75)],
  [(0,0,1,.5,1,.25,.25,.5,.5)],
  [(1,1,MAX,0,0,0,0,0,0)], [],
  [(2,2,0,.125,.25,.125,0,.25,.5)],
  [(3,4,.5,.25,.125,.5,.25,.125,.25)],
  [],[(2,2,.5,1,.25,.125,.25,.5,.125)],[],[],[],[(3,3,.25,-.25,1,0,.5,0,0)]
 ],
 [
  [(2,3,.75,1,.25,.25,.5,.75,.25)],
  [(0,0,.25,.125,-.5,0,0,.25,.25)],
  [(2,2,1,0,0,0,0,0,0)], [],
  [(4,4,.125,-.5,.25,.5,.75,.125,.25)],
  [(2,3,.125,.25,.5,0,0,0,0)],
  [],[(1,1,1,.5,.75,1,1,1,1)],[],[],[],[]
 ],
]
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def header(compression=exr.ZIPS_COMPRESSION):
    return dict(type=exr.deepscanline,compression=compression,
        colorInteropID="lin_rec709_scene",ocioColorSpace="Linear Rec.709",
        chromaticities=(.64,.33,.30,.60,.15,.06,.3127,.329),
        adoptedNeutral=np.array([.3127,.329],np.float32),whiteLuminance=100.,
        worldToCamera=np.eye(4,dtype=np.float32),
        dataWindow=(np.array([-2,3],np.int32),np.array([W-3,H+2],np.int32)),
        displayWindow=(np.array([-3,2],np.int32),np.array([W-2,H+3],np.int32)),
        kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated")
def make(grid,compression=exr.ZIPS_COMPRESSION):
    channels={}
    for i,n in enumerate(NAMES):
        a=np.empty((H,W),object)
        for j,pixel in enumerate(grid):
            a.flat[j]=np.array([p[i] for p in pixel],DTYPES[n]) if pixel else None
        channels[n]=exr.Channel(n,a,1,1,n in ALPHA)
    return header(compression),channels
def write(path,h,ch):exr.File(h,ch).write(str(path))
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    for i,grid in enumerate(P):
        h,c=make(grid,exr.NO_COMPRESSION if i==0 else exr.ZIPS_COMPRESSION)
        write(folder/f"chromatic_deep_merge_{i}.exr",h,c)
def read(path):
    with exr.File(str(path),separate_channels=True) as f:
        assert len(f.parts)==1
        return dict(f.header()),{n:(c.pixels.copy(),c.type(),c.pLinear) for n,c in f.channels().items()}
def attrs(path):
    b=path.read_bytes();i=8;a={}
    while b[i]:
        j=b.index(0,i);name=b[i:j];i=j+1
        j=b.index(0,i);ty=b[i:j];i=j+1
        n=struct.unpack_from("<I",b,i)[0];i+=4
        a[name]=(ty,b[i:i+n]);i+=n
    return a
def records(paths):
    all_sources=[read(p)[1] for p in paths]
    result=[]
    for i in range(W*H):
        samples=[]
        for si,src in enumerate(all_sources):
            if src["Z"][0].flat[i] is None:continue
            for j in range(len(src["Z"][0].flat[i])):
                samples.append((si,j,tuple(src[n][0].flat[i][j] for n in NAMES)))
        samples.sort(key=lambda x:(float(x[2][0]),float(x[2][1]),x[0],x[1]))
        result.append([x[2] for x in samples])
    return result
def verify_native(out,paths):
    h,c=read(out);ref=read(paths[0])[1]
    assert h["type"]==exr.deepscanline
    assert h["kimoDeepChromatic"]==PROFILE and h["kimoAlphaMode"]=="component_associated"
    assert set(c)==set(NAMES)
    rows=records(paths)
    total=0
    for n,k in zip(NAMES,range(len(NAMES))):
        assert c[n][1:]==ref[n][1:]
        for i,expected in enumerate(rows):
            got=c[n][0].flat[i]
            if not expected:assert got is None;continue
            want=np.array([p[k] for p in expected],DTYPES[n])
            uint=np.uint16 if DTYPES[n]==np.float16 else np.uint32
            assert np.array_equal(got.view(uint),want.view(uint)),(i,n,got,want)
            total+=len(want)
    metadata=[b"dataWindow",b"displayWindow",b"colorInteropID",b"ocioColorSpace",b"chromaticities",b"adoptedNeutral",b"whiteLuminance",b"worldToCamera",b"pixelAspectRatio",b"screenWindowWidth",b"screenWindowCenter"]
    ah=attrs(out);rh=attrs(paths[0]);assert all(ah[k]==rh[k] for k in metadata)
    return total,rows
def component(pixel,alpha_index,color_index):
    # Independent grouping by simultaneous points. Nonzero intervals in
    # admitted source union do not overlap; each isolated full slab contributes
    # its stored associated color/alpha. Coincident points use optical-depth
    # mixture (opaque multiplicity); separate locations use exact front OVER.
    t=1.;colors=[];alphas=[]
    i=0
    while i<len(pixel):
        z,b=pixel[i][:2];j=i+1
        if z==b:
            while j<len(pixel) and pixel[j][0]==z and pixel[j][1]==z:j+=1
        group=pixel[i:j]
        a=[float(s[alpha_index]) for s in group]
        v=[float(s[color_index]) if color_index is not None else 0. for s in group]
        opaque=[x for x,y in zip(v,a) if y==1.]
        if opaque:ga=1.;gt=0.;gc=math.fsum(opaque)/len(opaque)
        elif len(group)==1:ga=a[0];gt=1.-ga;gc=v[0]
        else:
            tau=[-math.log1p(-x) for x in a]
            total=math.fsum(tau)
            ga=-math.expm1(-total);gt=math.exp(-total)
            gc=math.fsum(x*(y/z if z else 1.) for x,y,z in zip(v,tau,a))*(ga/total if total else 1.)
        colors.append(t*gc);alphas.append(t*ga);t*=gt;i=j
    return math.fsum(colors),math.fsum(alphas)
def verify_flat(path,rows):
    expected={n:[] for n in ("A","AR","AG","AB","R","G","B")}
    for pixel in rows:
        for a,c in [(6,2),(7,3),(8,4),(5,None)]:
            color,alpha=component(pixel,a,c)
            expected[NAMES[a]].append(alpha)
            if c is not None:expected[NAMES[c]].append(color)
    with exr.File(str(path),separate_channels=True) as f:
        assert f.header()["kimoDeepChromatic"]==PROFILE
        worst=0.
        for n,v in expected.items():
            want=np.asarray(v,np.float32).reshape(H,W);got=f.channels()[n].pixels
            # f64 exp/log evaluation differences cannot legitimately produce
            # different values in these representable oracle fixtures.
            np.testing.assert_array_equal(got,want)
            worst=max(worst,float(np.max(np.abs(got-want))))
    return worst
def run(call,out,fixtures=FIXTURES):
    out.mkdir(parents=True,exist_ok=False)
    sources=[fixtures/f"chromatic_deep_merge_{i}.exr" for i in range(3)]
    before=[p.read_bytes() for p in sources]
    calls=[]
    def req(order,target,**kwargs):
        return dict(plates=[dict(source_path=str(p),sha256=sha(p)) for p in order],path=str(target),
            association=ASSOCIATION,coincident_points=COINCIDENT,**kwargs)
    def op(tool,args,ok=True):
        try:r=call(tool,**args)
        except RuntimeError as e:
            assert not ok,e;calls.append(dict(tool=tool,args=args,error=str(e)));return None
        assert ok,(args,r);calls.append(dict(tool=tool,args=args,result=r));return r
    checked=0;flats=0;worst=0.
    for label,order,compression in [("forward",sources,"none"),("reversed",sources[::-1],"zips")]:
        merged=out/(label+".exr");flat=out/(label+"_flat.exr")
        r=op("merge_deep_chromatic",req(order,merged,compression=compression))
        n,rows=verify_native(merged,order);checked+=n
        assert r["sha256"]==sha(merged) and r["reviewed_snapshot_and_final_source_sha_verified"]
        assert n==r["input_samples"]*9 and r["input_samples"]==r["output_deep_samples"]
        assert r["coincident_point_samples_beyond_first"]==4
        assert r["volume_samples"]==6
        op("flatten_deep_chromatic",dict(source_path=str(merged),path=str(flat),association=ASSOCIATION))
        worst=max(worst,verify_flat(flat,rows));flats+=W*H*7
        op("flatten_deep_exr",dict(source_path=str(merged),path=str(out/(label+"_scalar.exr"))),False)
        assert not (out/(label+"_scalar.exr")).exists()
    # New output may itself be a reviewed deep source; reject deliberate
    # structural overlap instead of splitting its native component samples.
    prior=out/"master.exr";prior.write_bytes(b"old master")
    negatives=[req(sources,prior),req(sources,sources[0]),req(sources[:1],out/"one.exr"),
               req([sources[0]]*2,out/"duplicate.exr")]
    q=req(sources,out/"bad_hash.exr");q["plates"][0]["sha256"]="0"*64;negatives.append(q)
    q=req(sources,out/"tie_guess.exr");q["coincident_points"]="ordered_over";negatives.append(q)
    q=req(sources,out/"wrong_alpha.exr");q["association"]="scalar";negatives.append(q)
    for fault in ("intersecting_volume","interior_point","bad_alpha","nan_emission","negative_z","back_before_front",
                  "missing_component","uint_component","half_mismatch","pLinear_mismatch","missing_basis",
                  "scalar_tag","unknown_metadata","camera_mismatch","color_mismatch","extra_aov","different_window"):
        h,c=make(P[1])
        def setval(n,i,value):
            a=c[n].pixels.flat[i].copy();a[0]=value;c[n].pixels.flat[i]=a
        if fault=="intersecting_volume":setval("ZBack",0,2.5);setval("Z",0,1.75)
        elif fault=="interior_point":setval("Z",0,1.5);setval("ZBack",0,1.5)
        elif fault=="bad_alpha":setval("AR",7,1.5)
        elif fault=="nan_emission":setval("B",7,np.nan)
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
    # Successful warm path use, then same-size/same-mtime mutation.
    warm=out/"warm_source.exr";warm.write_bytes(before[1]);stamp=warm.stat()
    q=req([sources[0],warm,sources[2]],out/"warm_merge.exr");op("merge_deep_chromatic",q)
    altered=bytearray(before[1]);altered[-1]^=1;warm.write_bytes(altered)
    os.utime(warm,ns=(stamp.st_atime_ns,stamp.st_mtime_ns));assert warm.stat().st_mtime_ns==stamp.st_mtime_ns
    q["path"]=str(out/"same_stat_rejected.exr");negatives.append(q)
    for bad in negatives:
        path=Path(bad["path"]);old=path.read_bytes() if path.exists() else None
        op("merge_deep_chromatic",bad,False)
        assert (path.read_bytes() if path.exists() else None)==old
    assert prior.read_bytes()==b"old master" and [p.read_bytes() for p in sources]==before
    assert not list(out.glob(".kimo-render-*"))
    rec=dict(sdk=exr.__version__,accepted=sum("result" in x for x in calls),refused=sum("error" in x for x in calls),
        native_words_exact=checked,analytical_flat_channel_pixels=flats,max_abs_f32_vs_oracle=worst,
        exact_registered_metadata=True,source_and_prior_unchanged=True,same_stat_replacement_refused=True,
        scalar_guard_verified=True,private_snapshots_removed=True)
    (out/"evidence.json").write_text(json.dumps(rec,indent=2));(out/"calls.json").write_text(json.dumps(calls,indent=2));return rec
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path)
    p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

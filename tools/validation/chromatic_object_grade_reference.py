#!/usr/bin/env python3
"""Independently authored ASWF OpenEXR deep object shot, analytical component
Beer–Lambert endpoints, exact rational point rounding, original/opaque package
reopen and v1 native editorial replay. No SDK dependency in production.
"""
import argparse
from fractions import Fraction
import hashlib
import json
import math
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr

from chromatic_finish_reference import COLOR, PROFILE, read_beauty, read_rgb, write_background
from deep_object_sequence_reference import (
    FIRST, RATE, ROOT, IDS, SINGLE_IDS, SELECTION, manifest, raw_sha, replay,
    request as scalar_request, rational_float32, sha,
)

FIX = ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_object_grade"
TOOL = "grade_verified_chromatic_deep_object_sequence"
GAIN = (2., .5, 4.)
W = H = 16
NAMES = ("Z","ZBack","AR","AG","AB","A","R","G","B")
def rec(z,back,alphas,rgb,identity):
    return (z,back,*alphas,*rgb,identity)
def write(path, grid, w=W, h=H, i=0, single=False, man=None, extra=None):
    ids=SINGLE_IDS if single else IDS
    names=NAMES+(("objectid",) if single else ("objectid0","objectid1"))
    a={n:np.empty((h,w),object) for n in names}
    for j,px in enumerate(grid):
        for k,n in enumerate(names):
            if not px:a[n].flat[j]=None;continue
            if k<len(NAMES):
                v=[p[k] for p in px]
                dtype=np.float16 if i%2 and n=="ZBack" else np.float32
            else:
                words=[ids[p[-1]] if p[-1] in range(len(ids)) else p[-1] for p in px]
                v=[u if single else (u&0xffffffff if n=="objectid0" else u>>32) for u in words]
                dtype=np.uint32
            a[n].flat[j]=np.array(v,dtype)
    header=dict(COLOR,type=exr.deeptile if i%2 else exr.deepscanline,
        compression=exr.ZIPS_COMPRESSION if i%2 else exr.NO_COMPRESSION,
        kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated",kimoPlateFrame=FIRST+i,
        kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=Fraction(24000,1001),
        idManifest=manifest(single) if man is None else man)
    if i%2:
        tile=exr.TileDescription();tile.xSize,tile.ySize=(5,3) if w<=16 else (64,32);tile.mode=exr.ONE_LEVEL;header["tiles"]=tile
    if extra:header.update(extra)
    exr.File(header,{n:exr.Channel(n,values,1,1,n not in ("R","G","B")) for n,values in a.items()}).write(str(path))
def read(path):
    with exr.File(str(path),separate_channels=True) as f:
        c={n:v.pixels.copy() for n,v in f.channels().items()}
        m=f.header()["idManifest"];assert m.size()==1;g=m[0]
        declared={e.id():dict(zip(g.getComponents(),e.text())) for e in g}
        selected={k for k,v in declared.items() if v in SELECTION}
    h,w=c["A"].shape
    for i,p in enumerate(c["A"].flat):
        samples=[]
        if p is not None:
            for j in range(len(p)):
                v=[float(c[n].flat[i][j]) for n in NAMES]
                identity=int(c["objectid"].flat[i][j]) if "objectid" in c else int(c["objectid0"].flat[i][j])+(int(c["objectid1"].flat[i][j])<<32)
                assert identity in declared
                samples.append((*v,identity in selected))
        yield samples
def optical(rows, bg, gain):
    """A brute-force regeneration of endpoints, not the engine active set
    or its per-original visibility weights. Integrate associated emission
    already graded and finally add the background in that component."""
    out=[0.,0.,0.,1.]
    ends=sorted({z for r in rows for z in r[:2]})
    for c in range(3):
        t=1.;light=[]
        def step(records, fractions):
            nonlocal t
            if not records:return
            op=[s for s in records if s[2+c]==1.]
            color=lambda s:s[6+c]*(gain[c] if s[-1] else 1.)
            if op:
                light.append(t*math.fsum(color(s) for s in op)/len(op));t=0.;return
            tau=[-math.log1p(-s[2+c]) for s in records]
            depth=math.fsum(d*f for d,f in zip(tau,fractions))
            source=math.fsum(color(s)*(d/s[2+c] if s[2+c] else 1.)*f for s,d,f in zip(records,tau,fractions))
            light.append(t*source*(-math.expm1(-depth)/depth if depth else 1.));t*=math.exp(-depth)
        for j,z in enumerate(ends):
            points=[r for r in rows if r[0]==r[1]==z];step(points,[1.]*len(points))
            if j+1<len(ends):
                b=ends[j+1];active=[r for r in rows if r[0]<r[1] and r[0]<=z and b<=r[1]]
                step(active,[(b-z)/(r[1]-r[0]) for r in active])
        light.append(t*float(bg[c]) if bg is not None else 0.);out[c]=math.fsum(light)
    return out
def exact_points(rows,bg,gain):
    out=[]
    assert all(r[1]==r[0] for r in rows) and len({r[0] for r in rows})==len(rows)
    for c in range(3):
        t=Fraction(1);v=Fraction(0)
        for r in sorted(rows,key=lambda p:p[0]):
            v+=t*Fraction(r[6+c])*Fraction(gain[c] if r[-1] else 1.)
            t*=1-Fraction(r[2+c])
        v+=t*Fraction(float(bg[c])) if bg is not None else 0
        out.append(rational_float32(v))
    return out+[1.]
def oracle(path,background,w,h,gain=GAIN,exact=False):
    bg=read_rgb(background)[0].reshape(-1,3) if background else None
    f=exact_points if exact else optical
    return np.array([f(s,bg[i] if bg is not None else None,gain) for i,s in enumerate(read(path))],np.float32).reshape(h,w,4)
def fixture(i=0):
    # Same-low/different-high selected hero and unselected pane; independent
    # channel opacities even when general A is contradictory. All rays use real Z.
    p=[
        [rec(4,4,(.5,.5,.5,.5),(1.5,-.25,.5),0),rec(1,1,(1,.5,0,.75),(.25,.5,.125),1)],
        [rec(2,2,(1,.5,0,1),(2,.25,-.125),0),rec(2,2,(1,0,1,.25),(.125,.75,1),1)],
        [rec(1,5,(.75,.125,.5,.25),(1.5,-.125,.5),0),rec(3,3,(.5,.25,.125,0),(.25,-.5,.125),2),rec(2,6,(.25,.75,.5,.875),(.5,.125,1),1)],
        [rec(1,1,(0,0,0,0),(.125,-.25,.5),2)],
        [],
        [rec(1,2,(1,1,1,0),(.25,.5,.75),1),rec(3,3,(0,0,0,1),(2.,2.,2.),0)],
        [rec(2,5,(1,.5,1,.25),(4.,.125,-.25),0),rec(2,5,(1,1,.25,1),(.25,-1.,.5),1)],
        [rec(1,1,(0,.5,.25,1),(-.25,.5,.125),1)],
    ]
    grid=[]
    for y in range(H):
        for x in range(W):
            a=p[(x+i)%8];grid.append(list(reversed(a)) if y%2 else list(a))
    return grid
def backing(i=0):
    y,x=np.mgrid[:H,:W]
    return np.stack((.5+x/16.,-.25+y/8.,.125+i/16.+(x+y)/32.),axis=2).astype(np.float32)
def request(sources,backs,out,w=W,h=H,gain=GAIN,single=False):
    q=scalar_request(sources,out,w,h,single=single)
    q.update(association="component_associated_scene_linear",gain_rgb=gain)
    for r,b in zip(q["frames"],backs,strict=True):
        if b:r["opaque_background"]=dict(path=str(b),bytes=b.stat().st_size,sha256=sha(b))
    return q
def generate(out):
    out.mkdir(parents=True,exist_ok=True)
    for i in range(2):
        deep=out/f"deep-{i}.exr";bg=out/f"back-{i}.exr";write(deep,fixture(i),i=i)
        write_background(bg,backing(i),np.ones((H,W),np.float32) if i else None,tiled=bool(i),attrs=dict(kimoPlateFrame=FIRST+i))
        (out/f"grade-{i}.f32le").write_bytes(oracle(deep,bg,W,H).astype("<f4").tobytes())
    deep=out/"opaque.exr";write(deep,[p+[rec(10,10,(1,1,1,1),(.25,.5,1),3)] for p in fixture()],single=True)
    (out/"opaque.f32le").write_bytes(oracle(deep,None,W,H).astype("<f4").tobytes())
    # Exact point-shutter adversaries; the backdrop term itself breaks a tie.
    # Selected zero-opacity emission is preserved (no unassociation).
    ulp=float(np.nextafter(np.float32(1),np.float32(2)));sub=float(np.nextafter(np.float32(0),np.float32(1)))
    pts=[
        [rec(1,1,(.5,.5,1,.5),(1.,-1.,1.),1),rec(2,2,(0,0,0,0),(2**-24,-2**-22,0),0)],
        [rec(1,1,(.5,.5,.5,.5),(0,0,0),1),rec(2,2,(0,0,0,0),(sub,-sub,sub),0)],
        [rec(1,1,(0,0,0,0),(ulp,-ulp,ulp),1),rec(2,2,(0,0,0,0),(-2**-25,2**-23,-2**-26),0)],
        [rec(1,1,(0,0,0,0),(2**100,-2**100,2**100),1),rec(2,2,(0,0,0,0),(2**-60,-2**-60,2**-60),0),rec(3,3,(1,1,1,1),(-2**100,2**100,-2**100),1)]
    ]
    rd=out/"rounding.exr";bg=out/"round-back.exr";write(rd,[pts[j%4] for j in range(W*H)])
    b=np.zeros((H,W,3),np.float32);b[:,0::4]=[2**-60,-2**-60,0];b[:,2::4]=[-2**-60,2**-60,-2**-60];write_background(bg,b)
    (out/"round.f32le").write_bytes(oracle(rd,bg,W,H,exact=True).astype("<f4").tobytes())
    # RGB or general opacity rounding to one cannot certify true coverage.
    almost=float(np.nextafter(np.float32(1),np.float32(0)))
    p=[rec(j,j,(almost,almost,almost,almost),(0,0,0),1) for j in range(64)]
    # Two nearly opaque red layers produce T_R=2^-48, too small to
    # recover from a FLOAT flattened alpha (it rounds to exactly one).
    # A bright signed HDR backing makes that otherwise tiny term measurable.
    small=out/"residual.exr";sb=out/"residual-back.exr"
    nearly=[rec(j,j,(almost,.5,.75,1.),(0.,0.,0.),1) for j in (1,2)]
    write(small,[nearly]*(W*H));bgv=np.zeros((H,W,3),np.float32);bgv[:]=[2**100,-2**80,2**60];write_background(sb,bgv)
    residual=oracle(small,sb,W,H,exact=True)
    assert tuple(residual[0,0])==(2**52,-2**78,2**56,1.)
    (out/"residual.f32le").write_bytes(residual.astype("<f4").tobytes())
    write(out/"underflow.exr",[p]+[[rec(1,1,(1,1,1,1),(0,0,0),1)]]*(W*H-1))
    bad=np.ones((H,W),np.float32);bad[-1,-1]=.5;write_background(out/"nonopaque.exr",backing(1),bad)
    write(out/"remap.exr",fixture(1),i=1,man=manifest(changed=True))
def compare(receipt,out,want,expect_exact=False):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert p==receipt["proof"] and sha(out/"provenance.json")==receipt["package"]["provenance_sha256"]
    assert sha(out/"manifest.json")==receipt["package"]["manifest_sha256"] and m["rate"]==RATE and m["alpha"]=="straight"
    assert p["model"]=="reviewed_chromatic_deep_object_radiance_grade_v1" and p["reviewed_snapshot_and_final_original_sha256"]
    values=[];exact=total=delta=0
    for i,(row,w) in enumerate(zip(m["frames"],want,strict=True)):
        f=out/row["file"];g=read_beauty(f);assert np.all(g[:,:,3]==1.) and sha(f)==row["sha256"]
        assert raw_sha(g)==p["frames"][i]["decoded_straight_rgba_f32le_sha256"]==receipt["package"]["frames"][i]["straight_rgba_f32le_sha256"]
        assert np.all(np.isfinite(g)) and np.all(np.isfinite(w))
        d=abs(g.view(np.uint32).astype(np.int64)-w.view(np.uint32).astype(np.int64));d[g==w]=0
        assert d.max()<=(0 if expect_exact else 1),(i,d.max(),np.unravel_index(np.argmax(d),d.shape),g.flat[np.argmax(d)],w.flat[np.argmax(d)])
        values.append(g);exact+=int(np.count_nonzero(g.view(np.uint32)==w.view(np.uint32)));total+=w.size;delta=max(delta,int(d.max()))
    return values,dict(total_words=total,bit_exact_words=exact,max_adjacent_code_error=delta)
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[FIX/f"deep-{i}.exr" for i in range(2)];bg=[FIX/f"back-{i}.exr" for i in range(2)]
    status={x:sha(x) for x in FIX.glob("*.exr")};stats={};hashes=[]
    for label,gain in [("grade",GAIN),("unity",(1.,1.,1.)),("selected-muted",(0.,0.,0.))]:
        dest=out/label;result=call(TOOL,**request(src,bg,dest,gain=gain))
        a,stats[label]=compare(result,dest,[oracle(s,b,W,H,gain) for s,b in zip(src,bg)])
        hashes.append([j["transmission_r_g_b_general_f64le_sha256"] for j in result["proof"]["frames"]])
        if label=="grade":stats["exact_timeline_replay_words"]=replay(call,dest,result,a,out,W,H)
    assert hashes[0]==hashes[1]==hashes[2]
    for label,s,b,single in [("opaque",FIX/"opaque.exr",None,True),("round",FIX/"rounding.exr",FIX/"round-back.exr",False),("residual",FIX/"residual.exr",FIX/"residual-back.exr",False)]:
        dest=out/label;r=call(TOOL,**request([s],[b],dest,single=single))
        compare(r,dest,[oracle(s,b,W,H,exact=label!="opaque")],expect_exact=label!="opaque")
    neg=[];proj=call("get_project");hist=call("history_list")
    for label,ls,bs,why in [
        ("late-no-backing",src,[bg[0],None],"reviewed opaque background required"),
        ("transmission-underflow",[FIX/"underflow.exr"],[None],"actually opaque"),
        ("nonopaque-backing",src,[bg[0],FIX/"nonopaque.exr"],"unit opacity"),
        ("id-remap",[src[0],FIX/"remap.exr"],bg,"mapping"),
    ]:
        target=out/label
        try:call(TOOL,**request(ls,bs,target))
        except RuntimeError as e:assert why in str(e),(label,e);neg.append(label)
        else:raise AssertionError(label)
        assert not target.exists() and call("get_project")==proj and call("history_list")==hist
    assert all(sha(k)==v for k,v in status.items())
    metrics=dict(sdk=exr.__version__,measurements=stats,all_four_transmission_hashes_invariant=True,negative_transactions=neg)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

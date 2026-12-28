#!/usr/bin/env python3
"""ASWF OpenEXR SDK deep density proof, independent high-precision Decimal
homogeneous extinction plus associated emission, original exact native
samples, separate backing oracle and direct editable replay.
"""
import argparse
from decimal import Decimal, localcontext
from fractions import Fraction
import hashlib
import json
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr
from chromatic_object_grade_reference import W,H,FIRST,ROOT,rec,write,request as finish_request
from chromatic_finish_reference import write_background,read_rgb
from deep_object_sequence_reference import SELECTION,rational_float32,sha,replay
from deep_delivery_reference import load,proof,bits,raw_attrs,downstream,composite,alternate_background,request as delivery_request

TOOL="remap_verified_chromatic_deep_density_sequence"
CONTRACT="scale_homogeneous_interval_extinction_and_emission_density"
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_density"
SCALE=2.
def selection_ids(path,selection):
    with exr.File(str(path),header_only=True) as f:
        g=f.header()["idManifest"][0]
        return {e.id() for e in g if dict(zip(g.getComponents(),e.text())) in selection}
def request(sources,out,w=W,h=H,scale=SCALE,selection=SELECTION,tile=None,compression="zips"):
    q=delivery_request(sources,out,w,h,tile=tile,compression=compression)
    del q["gain_rgb"];q.update(density_scale=scale,density_contract=CONTRACT,selection=selection)
    return q
def selected_mask(a,i,selection):
    p=a["A"].flat[i]
    if p is None:return np.zeros(0,bool)
    low=a["objectid0"].flat[i] if "objectid0" in a else a["objectid"].flat[i]
    high=a["objectid1"].flat[i] if "objectid1" in a else [0]*len(p)
    return np.array([(int(l)|(int(h)<<32)) in selection for l,h in zip(low,high)],bool)
def opacity_proof(spec,a,selected):
    p=proof(spec,a,selected);yes=hashlib.sha256();no=hashlib.sha256()
    for i,alpha in enumerate(a["A"].flat):
        if alpha is None:continue
        mask=selected_mask(a,i,selected)
        for j,pick in enumerate(mask):
            (yes if pick else no).update(b"".join(bits(a[n].flat[i][j],exr.FLOAT) for n in ("AR","AG","AB","A")))
    p.update(selected_opacity_bytes_sha256=yes.hexdigest(),unselected_opacity_bytes_sha256=no.hexdigest())
    return p
def rounded(x,negative=False):
    if not x:return np.float32(-0. if negative else 0.)
    return rational_float32(Fraction(x))
def physical(a,v,scale):
    # A separate 200-decimal optical oracle, not the source implementation's
    # f64 expm1/log1p ratio. The powers represent full-interval transmission.
    a=float(a);v=float(v);scale=float(np.float32(scale))
    if scale==1.:return np.float32(a),np.float32(v)
    if a==1.:
        if not scale:raise ValueError("undefined zero × infinite")
        return np.float32(a),np.float32(v)
    with localcontext() as ctx:
        ctx.prec=200
        alpha=Decimal(a);light=Decimal(v);s=Decimal(scale)
        if a==0.:
            return np.float32(a),rounded(light*s,np.signbit(v))
        if not scale:return np.float32(0),np.float32(-0. if np.signbit(v) else 0.)
        opacity=1-(1-alpha)**s
        native=rounded(opacity)
        if not 0<native<1:raise ValueError("unrepresentable positive finite extinction")
        return native,rounded(light*opacity/alpha,np.signbit(v))
def transformed(path,scale,selection):
    spec,a,_=load(path);picked=selection_ids(path,selection);b={n:x.copy() for n,x in a.items()}
    before=opacity_proof(spec,a,picked)
    cache={}
    for i,p in enumerate(a["A"].flat):
        if p is None:continue
        mask=selected_mask(a,i,picked)
        if not mask.any():continue
        dst={n:a[n].flat[i].copy() for n in ("R","G","B","AR","AG","AB","A")}
        for j,flag in enumerate(mask):
            if not flag:continue
            assert a["ZBack"].flat[i][j]>a["Z"].flat[i][j]
            for k,an in enumerate(("AR","AG","AB","A")):
                rn="RGB"[k] if k<3 else None
                v=a[rn].flat[i][j] if rn else np.float32(0.)
                alpha=a[an].flat[i][j]
                key=(int(np.float32(alpha).view(np.uint32)),int(np.float32(v).view(np.uint32)))
                if key not in cache:cache[key]=physical(alpha,v,scale)
                av,rv=cache[key];dst[an][j]=av
                if rn:dst[rn][j]=rv
        for n,v in dst.items():b[n].flat[i]=v
    return spec,b,picked,before,opacity_proof(spec,b,picked)
def check_density(sources,out,response,scale,selection=SELECTION):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert m==response["package"]["manifest"] and p==response["proof"] and m["schema"]=="kimo.verified-deep-exr-sequence.1"
    assert sha(out/"manifest.json")==response["package"]["manifest_sha256"] and sha(out/"provenance.json")==response["package"]["provenance_sha256"]
    assert p["model"]=="reviewed_chromatic_homogeneous_density_delivery_v1" and p["density_contract"]==CONTRACT
    refs=[];words=exact=delta=0;opacities_changed=0;unselected=0
    for src,row,report in zip(sources,m["frames"],p["frames"],strict=True):
        dst=out/row["file"];assert sha(dst)==row["sha256"] and dst.stat().st_size==row["bytes"]
        expected=transformed(src,scale,selection)
        spec,b,pick,before,want=expected
        got_spec,got,_=load(dst);assert got_spec==spec
        actual=opacity_proof(spec,got,pick)
        assert before==report["original_raw"] and actual==report["expected_edited_raw"]==report["reopened_edited_raw"]
        assert actual["pixel_sample_counts_u32le_sha256"]==before["pixel_sample_counts_u32le_sha256"]
        assert actual["selected_records"]==before["selected_records"]
        assert actual["unselected_rgb_bytes_sha256"]==before["unselected_rgb_bytes_sha256"]
        assert actual["unselected_opacity_bytes_sha256"]==before["unselected_opacity_bytes_sha256"]
        if scale==1.:assert actual==before==want
        opacities_changed+=int(actual["selected_opacity_bytes_sha256"]!=before["selected_opacity_bytes_sha256"])
        unselected+=before["sample_records"]-before["selected_records"]
        for name in spec:
            for i,(a,c) in enumerate(zip(b[name].flat,got[name].flat,strict=True)):
                if a is None:assert c is None or not len(c);continue
                assert len(a)==len(c)
                words+=len(a)
                if name not in ("R","G","B","A","AR","AG","AB"):
                    assert bits(a,spec[name][0])==bits(c,spec[name][0]);exact+=len(a);continue
                aa=a.view(np.uint32);cc=c.view(np.uint32)
                dist=np.abs(aa.astype(np.int64)-cc.astype(np.int64))
                mask=selected_mask(b,i,pick)
                assert np.all(aa[~mask]==cc[~mask]),(name,i)
                assert np.all(dist<=1),(name,i,dist.max(),a,c)
                exact+=int(np.count_nonzero(aa==cc));delta=max(delta,int(dist.max(initial=0)))
        aa=raw_attrs(src);bb=raw_attrs(dst);assert aa[b"idManifest"]==bb[b"idManifest"]
        assert hashlib.sha256(aa[b"idManifest"][1]).hexdigest()==report["id_manifest_original_compressed_attribute_sha256"]
        for k in (b"channels",b"chromaticities",b"pixelAspectRatio",b"whiteLuminance",b"adoptedNeutral",b"kimoPlateFrame",b"framesPerSecond"):
            if k in aa:assert aa[k]==bb[k]
        # Composite the independently reopened actual delivered native planes;
        # these are already compared to high-precision expected selected words.
        refs.append((spec,got,pick,before,actual))
    return [out/f["file"] for f in m["frames"]],refs,dict(total_native_words=words,bit_exact_native_words=exact,max_native_adjacent_code_error=delta,unselected_records_all_words_exact=unselected,frames_selected_opacity_modified=opacities_changed)
def fixture(i=0,opaque=True):
    tiny=float(np.nextafter(np.float32(0),np.float32(1)))*4.
    rows=[
        [rec(2,5,(.5,.25,.125,.375),(2.,-.25,.5),0),rec(1,1,(.5,1.,0.,.25),(.25,.75,.125),1)],
        [rec(1,4,(.5,.25,.125,.25),(.5,-.125,.25),2),rec(2,6,(.25,.75,.5,.625),(.25,.5,.125),1)],
        [rec(1,3,(0.,.5,0.,0.),(.125,-.25,-0.),2),rec(2,5,(.25,.25,.25,.25),(.5,.25,.125),0)],
        [],
        [rec(1,1,(1.,1.,1.,1.),(.25,-.125,1.),1),rec(2,6,(.125,.5,.75,.625),(2.,-.5,3.),0)],
        [rec(1,4,(tiny,tiny*2,tiny*4,tiny),(tiny,-tiny,-0.),2)],
        [rec(2,5,(1. if opaque else .75,.5,.25,1. if opaque else .5),(4.,.125,-.25),0),rec(3,4,(.25,.5,.5,.25),(.25,-1.,.5),1)],
        [rec(1,1,(.25,.5,.125,.75),(-0.,.5,.125),3)],
    ]
    return [list(reversed(rows[(x+i)%8])) if y%2 else list(rows[(x+i)%8]) for y in range(H) for x in range(W)]
def background(i):
    y,x=np.mgrid[:H,:W]
    return np.stack((.5+x/16.,-.25+y/8.,.125+i/16.+(x+y)/32.),axis=2).astype(np.float32)
def generate(out):
    out.mkdir(parents=True,exist_ok=True)
    for i in range(2):
        write(out/f"volume-{i}.exr",fixture(i,True),i=i)
        write_background(out/f"back-{i}.exr",background(i),attrs=dict(kimoPlateFrame=FIRST+i))
    write(out/"finite.exr",fixture(0,False))
    def one(name,s,i=0):write(out/(name+".exr"),[[s]]+[[] for _ in range(W*H-1)],i=i)
    one("point",rec(1,1,(.5,.5,.5,.5),(1.,1.,1.),0),i=1)
    one("saturate",rec(1,2,(.999,.5,.125,.25),(1.,1.,1.),0))
    one("underflow",rec(1,2,(float(np.nextafter(np.float32(0),np.float32(1))),.5,.125,.25),(1.,1.,1.),0))
    one("emission-overflow",rec(1,3,(0.,0.,0.,0.),(float(np.finfo(np.float32).max),1.,1.),0))
    with exr.File(str(out/"finite.exr"),separate_channels=True) as f:
        head=f.header();channels=f.channels();a=channels["AR"].pixels.copy()
        for i,v in enumerate(a.flat):
            if v is not None:a.flat[i]=v.astype(np.float16)
        channels["AR"]=exr.Channel("AR",a,1,1,True)
        exr.File(head,channels).write(str(out/"half-alpha.exr"))
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    s=[FIX/"volume-0.exr",FIX/"volume-1.exr"];backs=[FIX/"back-0.exr",FIX/"back-1.exr"]
    original={p:sha(p) for p in FIX.glob("*.exr")}
    d=out/"native-density";recpt=call(TOOL,**request(s,d,tile=[5,3]))
    delivered,expected,m=check_density(s,d,recpt,SCALE)
    assert m["frames_selected_opacity_modified"]==2
    alt=[]
    for i,b in enumerate(backs):
        f=out/f"alternate-{i}.exr";alternate_background(b,f,FIRST+i);alt.append(f)
    a,x,ma=composite(call,delivered,expected,backs,out/"finish-A",W,H)
    b,y,mb=composite(call,delivered,expected,alt,out/"finish-B",W,H)
    assert any(np.any(c!=d) for c,d in zip(x,y))
    replayed=replay(call,out/"finish-B",b,y,out,W,H)
    others={}
    for name,paths,scale in [("unity",s,1.),("lower-density",s,.5),("zero-finite",[FIX/"finite.exr"],0.)]:
        q=out/name;r=call(TOOL,**request(paths,q,scale=scale,compression="none"));_,_,others[name]=check_density(paths,q,r,scale)
    assert others["unity"]["frames_selected_opacity_modified"]==0 and others["zero-finite"]["frames_selected_opacity_modified"]==1
    negative=[];p=call("get_project");hist=call("history_list")
    for label,paths,scale,needle in [
        ("late-selected-point",[s[0],FIX/"point.exr"],2.,"point/coverage"),
        ("infinite-times-zero",[s[0]],0.,"zero times infinite"),
        ("finite-saturation",[FIX/"saturate.exr"],64.,"FLOAT endpoint"),
        ("finite-underflow",[FIX/"underflow.exr"],.25,"FLOAT endpoint"),
        ("half-opacity",[FIX/"half-alpha.exr"],2.,"original FLOAT A"),
        ("emission-overflow",[FIX/"emission-overflow.exr"],2.,"finite FLOAT storage"),
        ("no-clobber",s,2.,"exists")]:
        dest=d if label=="no-clobber" else out/label
        try:call(TOOL,**request(paths,dest,scale=scale))
        except RuntimeError as e:assert needle in str(e),(label,e);negative.append(label)
        else:raise AssertionError(label)
        assert call("get_project")==p and call("history_list")==hist
        if label!="no-clobber":assert not dest.exists()
    assert all(sha(p)==h for p,h in original.items())
    assert not list(out.glob(".kimo-deep-delivery-*"))
    stats=dict(sdk=exr.__version__,density_oracle="independent 200 decimal digits transmission power and associated source integration",volume_native=m,variants=others,alternate_A=ma,alternate_B=mb,exact_native_editorial_replay_words=replayed,negative_transactions=negative)
    (out/"evidence.json").write_text(json.dumps(stats,indent=2));(out/"receipt.json").write_text(json.dumps(recpt,indent=2))
    return stats
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

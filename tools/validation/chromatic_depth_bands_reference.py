#!/usr/bin/env python3
"""SDK-authored physical chromatic depth-band partition, independent
200-decimal retained-volume source/opacity and downstream ray integration.
Each original sample is independently intersected with every reviewed slab.
"""
import argparse
from decimal import Decimal,localcontext
from fractions import Fraction
from functools import lru_cache
import hashlib
import json
from pathlib import Path
import struct
import sys

import numpy as np
import OpenEXR as exr

from chromatic_light_group_shot_reference import (ROOT,FIRST,RATE,NAMES,BASE,CONTRACT,rec_light,author,rec,write,no_rgb,
    projection,decimal_optical,read_rgb,read_beauty,write_background,round_fraction_f32,load,raw_attrs,bits,sha)
from chromatic_contributions_reference import read_original
from deep_object_sequence_reference import replay, manifest

TOOL="partition_verified_chromatic_deep_depth_sequence"
MODEL="reviewed_native_chromatic_deep_depth_bands_v1"
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_depth_bands"
W,H=8,2
CUTS=(2.5,4.5)


def request(paths,out,cuts=CUTS,w=W,h=H,groups=NAMES,compression="zips"):
    q=dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,
        association="component_associated_scene_linear",overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",
        id_channel="objectid0",id_high_channel="objectid1",cuts=list(cuts),compression=compression,
        frames=[dict(frame=FIRST+i,source_path=str(p),bytes=p.stat().st_size,sha256=sha(p)) for i,p in enumerate(paths)])
    if groups:q.update(recorded_light_groups=list(reversed(groups)),additive_group_contract=CONTRACT)
    return q


def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    clear=(0.,)*4;black=(0.,)*3
    def p(z,b,a,r,id_):return rec_light(z,b,a,r,id_,tuple(float(x)*.25 for x in r),tuple(float(x)*.5 for x in r),tuple(float(x)*.125 for x in r))
    cases=[
        [p(1,7,(.75,.25,.5,.875),(1.5,-.25,.75),0),p(2,5,(.25,.875,.125,.5),(.25,.75,.5),1)],
        [p(4.5,4.5,(1.,.5,.125,.75),(.25,.5,.125),1),p(2.5,2.5,(.5,1.,.25,0.),(.5,1.,.125),0),
         p(1.5,1.5,(.25,.75,1.,1.),(.5,.25,.5),2)],
        [p(1,6,(0.,.5,1.,.25),(-.125,.5,.75),0),p(2,5,(.5,.75,.125,.125),(.5,.25,.125),1)],
        [],
        [p(6,8,(0.,0.,0.,0.),(-0.,2.**20,-2.**20),0)],
        [p(2.5,4.5,(.75,.5,.25,.125),(.25,-.5,1.),2)],
        [p(1,5,(0.,0.,0.,0.),(2.**18,-2.**18,.5),0),p(1,5,(0.,0.,0.,0.),(-2.**18,2.**18,0.),1)],
        [p(4.5,7,(.25,.125,.75,.25),(1.25,.125,.5),1),p(1,2.5,(.5,.25,.125,.75),(.5,.25,1.),0)],
    ]
    for i in range(2):
        grid=[cases[(j+i)%len(cases)] for j in range(W*H)]
        if i:grid=[list(reversed(p)) for p in grid]
        author(folder/f"source-{i}.exr",grid,W,H,i)
    tiny=float(np.nextafter(np.float32(0),np.float32(1)))
    author(folder/"tiny.exr",[[p(1,3,(tiny,.25,.125,.5),(.25,.125,.5),0)]]+[[]]*(W*H-1),W,H)
    # Same source frame clock with an actual native HALF back depth.
    author(folder/"half-input.exr",[[p(1,6,(.5,.5,.5,.5),(.25,.5,.75),0)]]+[[]]*(W*H-1),W,H)
    with exr.File(str(folder/"half-input.exr"),separate_channels=True) as f:
        ch=f.channels();a=ch["ZBack"].pixels.copy()
        for i,x in enumerate(a.flat):
            if x is not None:a.flat[i]=x.astype(np.float16)
        ch["ZBack"]=exr.Channel("ZBack",a,1,1,True)
        exr.File(f.header(),ch).write(str(folder/"half.exr"))


def ledger(spec,pixels):
    counts=hashlib.sha256();planes={n:hashlib.sha256() for n in spec};n=0
    for i,a in enumerate(pixels["A"].flat):
        k=0 if a is None else len(a);counts.update(struct.pack("<I",k));n+=k
        if k:
            for name,kind in spec.items():planes[name].update(bits(pixels[name].flat[i],kind[0]))
    return dict(sample_count_u32le_sha256=counts.hexdigest(),samples=n,native_planes_sha256={k:v.hexdigest() for k,v in planes.items()})


def round_native(value,negative_zero=False):
    """Exact integer nearest/even on the binary32 exponent grid, independently
    cross-checked against the prior ordered-word binary-search oracle."""
    negative=value<0 or (not value and negative_zero)
    v=abs(value);n,d=v.numerator,v.denominator
    if not n:
        return np.array([0x80000000 if negative else 0],np.uint32).view(np.float32)[0]
    exponent=n.bit_length()-d.bit_length()
    if (n < (d<<exponent) if exponent>=0 else (n<<(-exponent))<d):exponent-=1
    shift=-149 if exponent< -126 else exponent-23
    if shift>=0:den=d<<shift;num=n
    else:den=d;num=n<<(-shift)
    q,r=divmod(num,den)
    if 2*r>den or (2*r==den and q&1):q+=1
    if exponent < -126:
        word=q
    else:
        if q==(1<<24):q>>=1;exponent+=1
        if exponent>127:raise OverflowError("exact result rounds outside finite FLOAT32")
        word=((exponent+127)<<23)|(q-(1<<23))
    return np.array([word|(0x80000000 if negative else 0)],np.uint32).view(np.float32)[0]


@lru_cache(maxsize=131072)
def log_transmission(a):
    # Always called within 200-digit context. Reuse the original optical
    # thickness for all native fragments of this stored alpha.
    return (Decimal(1)-Decimal(a)).ln()


@lru_cache(maxsize=131072)
def opacity_factor(a,z,zb,left,right):
    a=float(a)
    with localcontext() as ctx:
        ctx.prec=200
        frac=(Decimal(right)-Decimal(left))/(Decimal(zb)-Decimal(z))
        if a==0.:return np.float32(a),frac
        if a==1.:return np.float32(a),Decimal(1)
        av=Decimal(a)
        new=Decimal(1)-(frac*log_transmission(a)).exp()
        word=round_native(Fraction(new))
        if not 0.<word<1.:raise ValueError("finite positive extinction endpoint collapse")
        return word,new/av


@lru_cache(maxsize=131072)
def rgb_scaled(v,f):
    with localcontext() as ctx:
        ctx.prec=200
        return round_native(Fraction(Decimal(v)*f),bool(np.signbit(v)))


def independent_bands(path,cuts):
    spec,a,_=load(path)
    cuts=[float(np.float32(x)) for x in cuts]
    intervals=list(zip([0.,*cuts],[*cuts,None]))
    arrays=[{n:np.empty(a[n].shape,object) for n in spec} for _ in intervals]
    flags=[np.empty(a["A"].shape,object) for _ in intervals]
    stats=dict(original_records=0,point_records=0,volume_records=0,split_originals=0,complete_fragments=0,clipped_fragments=0,total_fragments=0)
    for i,px in enumerate(a["A"].flat):
        vals=[{n:[] for n in spec} for _ in intervals];clip_flags=[[] for _ in intervals]
        if px is not None:
            for j in range(len(px)):
                s={n:v.flat[i][j] for n,v in a.items()}
                z,zb=float(s["Z"]),float(s["ZBack"])
                stats["original_records"]+=1
                stats["point_records" if z==zb else "volume_records"]+=1
                fragments=0
                for k,(near,far) in enumerate(intervals):
                    if z==zb:
                        if not (near<=z and (far is None or z<far)):continue
                        left=right=z
                    else:
                        left=max(z,near);right=min(zb,far) if far is not None else zb
                        if left>=right:continue
                    fragments+=1
                    copy=dict(s)
                    clipped=(left!=z or right!=zb)
                    if clipped:
                        copy["Z"]=np.float32(left) if spec["Z"][0]==exr.FLOAT else np.float16(left)
                        copy["ZBack"]=np.float32(right) if spec["ZBack"][0]==exr.FLOAT else np.float16(right)
                        assert float(copy["Z"])==left and float(copy["ZBack"])==right
                        for c,alpha in zip("RGBA",("AR","AG","AB","A")):
                            op,ratio=opacity_factor(float(s[alpha]),z,zb,left,right);copy[alpha]=op
                            if c!="A":
                                copy[c]=rgb_scaled(float(s[c]),ratio)
                                for n in spec:
                                    if n.endswith("."+c):copy[n]=rgb_scaled(float(s[n]),ratio)
                    clip_flags[k].append(clipped)
                    for n in spec:vals[k][n].append(copy[n])
                    stats["clipped_fragments" if clipped else "complete_fragments"]+=1
                assert fragments>0
                stats["total_fragments"]+=fragments
                stats["split_originals"]+=int(fragments>1)
        for k,out in enumerate(arrays):
            for name in spec:
                t={exr.FLOAT:np.float32,exr.HALF:np.float16,exr.UINT:np.uint32}[spec[name][0]]
                out[name].flat[i]=np.asarray(vals[k][name],t) if vals[k][name] else None
            flags[k].flat[i]=clip_flags[k]
    return spec,arrays,flags,stats,ledger(spec,a)


def check(receipt,dest,sources,cuts):
    m=json.loads((dest/"manifest.json").read_text());p=json.loads((dest/"provenance.json").read_text())
    assert m==receipt["package"]["manifest"] and p==receipt["proof"];assert p["model"]==MODEL
    for k in ("manifest","provenance"):assert sha(dest/(k+".json"))==receipt["package"][k+"_sha256"]
    assert m["cuts_binary32"]==[float(np.float32(x)) for x in cuts]
    metrics=dict(words=0,bit_exact=0,unclipped_words=0,depth_id_words=0,max_ulps=0,original_records=0,fragments=0,split_originals=0,clipped_fragments=0)
    out={band["name"]:[] for band in m["bands"]}
    for b in m["bands"]:
        for k in ("manifest","provenance"):assert sha(dest/b["directory"]/(k+".json"))==b[k+"_sha256"]
    for i,src in enumerate(sources):
        spec,arrays,flags,stats,before=independent_bands(src,cuts)
        report=p["frames"][i]
        assert report["source"]["sha256"]==sha(src) and report["original_raw"]==before and report["stats"]==stats
        for k in ("original_records","split_originals","clipped_fragments"):metrics[k]+=stats[k]
        metrics["fragments"]+=stats["total_fragments"]
        for j,(band,expected,flag,rep) in enumerate(zip(m["bands"],arrays,flags,report["bands"],strict=True)):
            row=band["frames"][i];path=dest/band["directory"]/row["file"];out[band["name"]].append(path)
            assert path.stat().st_size==row["bytes"] and sha(path)==row["sha256"]
            got_spec,got,_=load(path)
            # OpenEXR Python reports NUM_PIXELTYPES when an entire channel
            # contains no decoded samples; its exact declared on-disk native
            # channel type is still present in the raw chlist checked below.
            if all(v is None for v in got["A"].flat):
                assert set(got_spec)==set(spec)
                assert all(got_spec[n][1:]==spec[n][1:] and got_spec[n][0] in (spec[n][0],exr.NUM_PIXELTYPES) for n in spec)
            else:assert got_spec==spec
            assert rep["band"]==band["name"]
            assert ledger(spec,got)==rep["expected_raw"]==rep["reopened_raw"]
            raw=raw_attrs(src);hdr=raw_attrs(path)
            for name in (b"idManifest",b"channels",b"colorInteropID",b"whiteLuminance",b"chromaticities",b"kimoDeepChromatic",b"kimoAlphaMode",b"kimoPlateFrame",b"kimoPlateRateDen",b"kimoPlateRateNum",b"framesPerSecond"):
                assert raw[name]==hdr[name],name
            assert hashlib.sha256(raw[b"idManifest"][1]).hexdigest()==report["original_compressed_id_manifest_sha256"]
            for n,kind in spec.items():
                for v,w,f in zip(got[n].flat,expected[n].flat,flag.flat,strict=True):
                    if w is None:assert v is None;continue
                    assert len(v)==len(w)==len(f)
                    dt={exr.FLOAT:np.uint32,exr.HALF:np.uint16,exr.UINT:np.uint32}[kind[0]]
                    aa=v.view(dt);bb=w.view(dt)
                    delta=np.abs(aa.astype(np.int64)-bb.astype(np.int64));delta[v==w]=0
                    for jndex,clipped in enumerate(f):
                        if not clipped or n in ("Z","ZBack","objectid0","objectid1"):
                            assert aa[jndex]==bb[jndex],(n,v,w,f)
                            if not clipped:metrics["unclipped_words"]+=1
                            if n in ("Z","ZBack","objectid0","objectid1"):metrics["depth_id_words"]+=1
                    assert int(delta.max())<=1,(n,v,w,delta)
                    metrics["max_ulps"]=max(metrics["max_ulps"],int(delta.max()))
                    metrics["words"]+=len(v);metrics["bit_exact"]+=int(np.count_nonzero(aa==bb))
    assert metrics["original_records"]==p["aggregate_original_samples"] and metrics["fragments"]==p["aggregate_fragment_samples"]
    return metrics,out


def project(call,sources,out,prefix):
    return [projection(call,p,out/f"{prefix}-{i}.exr") for i,p in enumerate(sources)]


def finish(call,plates,backs,dest,w,h):
    q=dict(output_dir=str(dest),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,
        association="component_associated_scene_linear",overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",
        plates=[dict(name=n,role="holdout" if n=="Veil" else "beauty",id_channel="objectid0",id_high_channel="objectid1") for n in plates],frames=[])
    for i,bg in enumerate(backs):
        q["frames"].append(dict(frame=FIRST+i,sources=[dict(plate=n,source_path=str(p[i]),bytes=p[i].stat().st_size,sha256=sha(p[i])) for n,p in plates.items()],
            opaque_background=dict(path=str(bg),bytes=bg.stat().st_size,sha256=sha(bg))))
    r=call("render_verified_chromatic_deep_contribution_sequence",**q)
    actual=[];trans=[];metrics=dict(words=0,bit_exact=0,max_ulps=0,transmission_words=0,transmission_bit_exact=0,transmission_max_ulps=0)
    for i,(bg,row) in enumerate(zip(backs,r["package"]["manifest"]["frames"],strict=True)):
        data=[read_original(p[i],n)[0] for n,p in plates.items()]
        rgb=read_rgb(bg)[0].reshape(-1,3)
        want=np.array([decimal_optical([r for a in rows for r in a],rgb[j],rounder=round_native) for j,rows in enumerate(zip(*data,strict=True))],np.float32).reshape(h,w,4)
        got=read_beauty(dest/"beauty"/row["file"])
        a=got.view(np.uint32);b=want.view(np.uint32);d=np.abs(a.astype(np.int64)-b.astype(np.int64));d[got==want]=0
        # Exact original-encoded independent optics can disagree close to
        # cancellation by more adjacent codes; this bound exposes it rather
        # than pretending original interval recombination is exact.
        assert np.max(np.abs(got.astype(np.float64)-want.astype(np.float64))/np.maximum(1,np.maximum(np.abs(got),np.abs(want))))<=2e-6
        metrics["words"]+=got.size;metrics["bit_exact"]+=int(np.count_nonzero(a==b));metrics["max_ulps"]=max(metrics["max_ulps"],int(d.max()))
        # Total residual independently multiplies complete encoded original
        # component transmissions. It is independent of depth event ordering.
        with localcontext() as ctx:
            ctx.prec=200
            expected_t=[]
            for rows in zip(*data,strict=True):
                rays=[r for a in rows for r in a];v=[]
                for c in range(4):
                    t=Decimal(1)
                    for rec_ in rays:t*=Decimal(1)-Decimal(rec_[3+c])
                    v.append(np.float32(t) if t in (0,1) else round_native(Fraction(t)))
                expected_t.append(v)
        want_t=np.asarray(expected_t,np.float32).reshape(h,w,4)
        with exr.File(str(dest/row["file"]),separate_channels=True) as f:
            actual_t=np.stack([f.channels()["ray.T"+c].pixels.copy() for c in "RGBA"],axis=2)
        td=np.abs(actual_t.view(np.uint32).astype(np.int64)-want_t.view(np.uint32).astype(np.int64))
        assert int(td.max())<=1,(int(td.max()),actual_t.flat[td.argmax()],want_t.flat[td.argmax()])
        metrics["transmission_words"]+=want_t.size
        metrics["transmission_bit_exact"]+=int(np.count_nonzero(td==0))
        metrics["transmission_max_ulps"]=max(metrics["transmission_max_ulps"],int(td.max()))
        trans.append(actual_t);actual.append(got)
    return r,actual,trans,metrics


def recombine_measure(original,split,trans_a,trans_b):
    delta=0.;normalized=0.;tr=0.;exact=0;words=0
    for a,b,x,y in zip(original,split,trans_a,trans_b,strict=True):
        diff=np.abs(a.astype(np.float64)-b.astype(np.float64))
        delta=max(delta,float(diff.max()))
        normalized=max(normalized,float(np.max(diff/np.maximum(1.,np.maximum(np.abs(a),np.abs(b))))))
        tr=max(tr,float(np.max(np.abs(x.astype(np.float64)-y.astype(np.float64)))))
        exact+=int(np.count_nonzero(a.view(np.uint32)==b.view(np.uint32)));words+=a.size
    return dict(max_abs_color_error=delta,max_error_relative_to_rgb_or_unity=normalized,max_transmission_change=tr,exact_words=exact,total_words=words)


def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[FIX/"source-0.exr",FIX/"source-1.exr"]
    target=out/"bands";q=request(src,target);r=call(TOOL,**q);m,out_paths=check(r,target,src,CUTS)
    empty=out/"final-empty";e=call(TOOL,**request(src,empty,(*CUTS,100.),compression="none"));em,_=check(e,empty,src,(*CUTS,100.))
    assert all(row["bands"][-1]["reopened_raw"]["samples"]==0 for row in e["proof"]["frames"])
    core=project(call,src,out,"original-core");splits={n:project(call,p,out,n) for n,p in out_paths.items()}
    # The optical-only path remains useful for ordinary original chromatic
    # masters. It must produce identical base words to first splitting a
    # reviewed multilayer original and explicitly projecting each band.
    basic=out/"base-only-bands";bq=request(core,basic,groups=())
    br=call(TOOL,**bq);basic_metrics,basic_paths=check(br,basic,core,CUTS)
    for name,paths in basic_paths.items():
        for a,b in zip(paths,splits[name],strict=True):
            sa,pa,_=load(a);sb,pb,_=load(b)
            assert sa==sb and ledger(sa,pa)==ledger(sb,pb)
    backs=[];veil=[]
    for i in range(2):
        b=out/f"back-{i}.exr";img=np.empty((H,W,3),np.float32);img[:]=(.25,.125,.5)
        write_background(b,img,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i));backs.append(b)
        raw=out/f"veil-raw-{i}.exr";v=out/f"veil-{i}.exr"
        write(raw,[[rec(2,6,(.125,.5,.25,.25),(0.,0.,0.),1)] if j%2 else [] for j in range(W*H)],W,H,i)
        no_rgb(raw,v);veil.append(v)
    ra,a,ta,ma=finish(call,dict(Core=core,Veil=veil),backs,out/"original-finish",W,H)
    rb,b,tb,mb=finish(call,dict(splits,Veil=veil),backs,out/"split-finish",W,H)
    compare=recombine_measure(a,b,ta,tb)
    assert compare["max_error_relative_to_rgb_or_unity"]<=2e-6 and compare["max_transmission_change"]<=2e-7
    before=call("get_project");hist=call("history_list");prior={p:sha(p) for p in target.rglob("*") if p.is_file()}
    refused=[]
    def refuse(label,q,needle):
        try:call(TOOL,**q)
        except RuntimeError as e:assert needle in str(e),(label,e)
        else:raise AssertionError(label)
        if Path(q["output_dir"])!=target:assert not Path(q["output_dir"]).exists()
        assert call("get_project")==before and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
        refused.append(label)
    refuse("no-clobber",q,"exists")
    refuse("tiny-opacity-collapse",request([FIX/"tiny.exr"],out/"tiny",(2.,)),"extinction rounds")
    refuse("nonrepresentable-half-cut",request([FIX/"half.exr"],out/"half",(2.4999,)),"exactly representable in original HALF")
    for label,needle,mut in [
        ("duplicate-cuts","strictly increasing",lambda q:q.update(cuts=[2.,2.])),
        ("collapsed-float-cuts","strictly increasing",lambda q:q.update(cuts=[2.,2.+1e-10])),
        ("descending-cuts","strictly increasing",lambda q:q.update(cuts=[4.,2.])),
        ("stale-original","SHA256",lambda q:q["frames"][-1].update(sha256="0"*64)),
        ("missing-group-route","exactly native",lambda q:q["recorded_light_groups"].pop()),
        ("wrong-group-contract","explicit disjoint component-associated",lambda q:q.update(additive_group_contract="unknown")),
    ]:
        bad=request(src,out/label);mut(bad);refuse(label,bad,needle)
    # Re-reviewed malformed data is not permission to infer a different
    # material or to ignore an invalid selected/unselected hidden record.
    for label,needle in [("late-dictionary","semantics changed"),("unknown-paired-id","undeclared native sample identity"),("nonfinite-group","nonfinite selected chromatic optical sample")]:
        modified=out/(label+".exr")
        with exr.File(str(src[1]),separate_channels=True) as f:
            hdr=f.header();ch=f.channels()
            if label=="late-dictionary":hdr["idManifest"]=manifest(changed=True)
            else:
                n="objectid1" if label=="unknown-paired-id" else "key.R"
                plane=ch[n].pixels.copy()
                i=next(i for i,v in enumerate(plane.flat) if v is not None and len(v))
                values=plane.flat[i].copy();values[-1]=0x12345678 if label=="unknown-paired-id" else np.nan
                plane.flat[i]=values;ch[n]=exr.Channel(n,plane,1,1,ch[n].pLinear)
            exr.File(hdr,ch).write(str(modified))
        refuse(label,request([src[0],modified],out/label),needle)
    assert all(sha(p)==v for p,v in prior.items())
    result=dict(sdk=exr.__version__,partition=m,empty_tail=em,base_only_optical_partition=basic_metrics,original_optical=ma,recombined_optical=mb,native_recombine_rounding=compare,refusals=refused)
    (out/"evidence.json").write_text(json.dumps(result,indent=2))
    return result

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

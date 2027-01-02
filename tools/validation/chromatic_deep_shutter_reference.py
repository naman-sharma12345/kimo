#!/usr/bin/env python3
"""Independent actual SDK high-rate original deep optical shutter sampling.
Each source phase's full original ray is solved independently at 200 digits
before exact integer-response integration, including moving backing covariance.
"""
import argparse,hashlib,json,shutil,sys,tempfile
from decimal import Decimal as D,localcontext
from fractions import Fraction
from pathlib import Path
import numpy as np
import OpenEXR as exr

from chromatic_multipart_shot_reference import (ROOT,FIRST,W,H,LAYERS,FACILITY_ORDER,
    read_part,sha,read_beauty,read_rgb)
from chromatic_id_partitions_reference import manifest
from chromatic_object_grade_reference import rec,write
from chromatic_contributions_reference import no_rgb,request as old_request
from chromatic_finish_reference import write_background
from chromatic_light_group_shot_reference import optical_tau
from chromatic_depth_bands_reference import round_native
TOOL="render_verified_chromatic_deep_shutter_sequence"
MODEL="reviewed_native_chromatic_deep_shutter_exposure_v1"
SCHEMA="kimo.verified-chromatic-deep-shutter.1"
RATE=dict(num=24000,den=1001)
K=3
SOURCE_FIRST=FIRST*K
SOURCE_RATE=dict(num=72000,den=1001)
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_deep_shutter"
NAMES=["exposure.L"+c for c in "RGB"]+["exposure.T"+c for c in "RGBA"]
LEDGERS=[f"{kind}.{n}.{c}" for n in LAYERS for kind,cs in (("rad","RGB"),("abs","RGBA")) for c in cs]
def clock(i,j,k=K,rate=RATE):
    sr=Fraction(rate["num"]*k,rate["den"]);frame=FIRST*k+i*k+j
    return dict(kimoPlateFrame=frame,kimoPlateRateNum=sr.numerator,kimoPlateRateDen=sr.denominator,framesPerSecond=sr)
def original_author(path,grid,plate,w,h,i,j):
    tags=clock(i,j)
    if plate=="Veil":
        with tempfile.TemporaryDirectory() as d:
            raw=Path(d)/"deep.exr";write(raw,grid,w,h,i*K+j,man=manifest(plate),extra=tags);no_rgb(raw,path)
    else:write(path,grid,w,h,i*K+j,man=manifest(plate),extra=tags)
def original_back(path,rgb,i,j):
    write_background(path,rgb,np.ones(rgb.shape[:2],np.float32),attrs=clock(i,j))
def phase_source(folder,i,j):
    return dict(plate={n:folder/f"{n}-{i}-{j}.exr" for n in LAYERS},back=folder/f"back-{i}-{j}.exr",facility=folder/f"facility-{i}-{j}.exr")
def sdk_multipart(path,parts):
    handles=[];out=[]
    try:
        for n in FACILITY_ORDER:
            f=exr.File(str(parts[n]),separate_channels=True);handles.append(f);h=dict(f.header());h.pop("name",None)
            if n=="Veil":h["compression"]=exr.RLE_COMPRESSION
            ch={k:exr.Channel(k,v.pixels.copy(),1,1,v.pLinear) for k,v in f.channels().items()}
            out.append(exr.Part(h,ch,n))
        exr.File(out).write(str(path))
    finally:
        handles.clear()
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    a,b,c=LAYERS;clear=(0.,)*4;black=(0.,)*3;opaque=(1.,)*4
    for i in range(2):
        for j in range(K):
            # Record actual source phase frames; different time phases must
            # never extinguish one another as if simultaneous depths.
            huge=(2.**75,1.,-2.**75)[j]
            cov_op=(.5,1.,0.)[j]
            cases=[
                {a:[rec(1,1,clear,(huge,-huge,0.),0)]},
                {c:[rec(1,1,(cov_op,0.,0.,1. if j==1 else 0.),black,0)]},
                {a:[rec(1.+j,5.+j,(.25,.5,.875,.75),(1.5,-.125,.75),0)],
                 b:[rec(2.,6.,(.75,.25,.125,.125),(.75,.5,-.5),1)],
                 c:[rec(2.5,5.,(.875,.5,.0625,.25),black,0)]},
                {a:[rec(3,3,(1.,.5,1.,0.),(2.,-.25,1.),0)],
                 b:[rec(3,3,(1.,1.,.5,0.),(-.5,.25,2.),0)] if j!=2 else [rec(1,1,opaque,(.75,.5,.25),1)],
                 c:[rec(3,3,(1.,.25,.125,1.),black,0)]},
                {}, # constant signed-zero background across all held bins
                {a:[rec(1,1,clear,((1.,2.**-24,-1.)[j],-(1.,2.**-24,-1.)[j],0.),0)]},
                # Known grid-aligned moving occluder: present in exactly
                # two bins, the temporal expected transmission is 1/3.
                {b:[rec(2,2,opaque,(.75,.25,.5),1)]} if j!=2 else {},
                {c:[rec(1,1,(0.,0.,0.,1.),black,1)],b:[rec(2,2,clear,(2.,2.,2.),1)]},
            ]
            src=phase_source(folder,i,j)
            for n in LAYERS:
                grid=[cases[(p+i)%len(cases)].get(n,[]) for p in range(W*H)]
                original_author(src["plate"][n],grid,n,W,H,i,j)
            rgb=np.empty((H,W,3),np.float32)
            for p in range(W*H):
                k=(p+i)%len(cases)
                rgb.reshape(-1,3)[p]=black if k in (0,5,6) else ((.5,2.,.25)[j],.125,-.5) if k==1 else (-0.,.125,-0.) if k==4 else (.25+.125*j,.125,-.5)
            original_back(src["back"],rgb,i,j)
            sdk_multipart(src["facility"],src["plate"])

def request(rows,out,w=W,h=H,weights=(1,1,1),open_bin=0,close_bin=3,named=True,backing=True,shared=False):
    q=dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,
        source_first_frame=SOURCE_FIRST,source_rate=SOURCE_RATE,source_bins_per_frame=K,
        shutter_open_bin=open_bin,shutter_close_bin=close_bin,exposure_response_weights=list(weights),
        phase_model="reviewed_held_source_bin_representatives",named_plate_ledgers=named,
        gamut=0,reference_white_nits=100.,association="component_associated_scene_linear",overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",
        plates=[dict(name=n,role="holdout" if n=="Veil" else "beauty",id_channel="objectid0",id_high_channel="objectid1") for n in reversed(LAYERS)],
        frames=[])
    for i,phases in enumerate(rows):
        f=dict(frame=FIRST+i,phases=[])
        for j in range(open_bin,close_bin):
            src=phases[j]
            def s(n):
                p=src["facility"] if shared else src["plate"][n]
                v=dict(plate=n,source_path=str(p),bytes=p.stat().st_size,sha256=sha(p))
                if shared:v.update(source_part_index=FACILITY_ORDER.index(n),source_part_name=n)
                return v
            r=dict(bin=j,source_frame=SOURCE_FIRST+i*K+j,sources=[s(n) for n in reversed(LAYERS)])
            if backing:
                p=src["back"];r["opaque_background"]=dict(path=str(p),bytes=p.stat().st_size,sha256=sha(p))
            f["phases"].append(r)
        q["frames"].append(f)
    return q

def optical(rows,with_ledgers=True):
    # Reconstruct each physical depth cell independently, not by using the
    # engine's visibility weights or sequentially flattening original plates.
    if not rows:return (D(0),)*3,(D(1),)*4,tuple(D(0) for _ in LEDGERS)
    with localcontext() as ctx:
        ctx.prec=200;one=D(1);zero=D(0);ends=sorted({z for r in rows for z in r[1:3]});cells=[]
        for i,z in enumerate(ends):
            cells.append([(r,one) for r in rows if r[1]==r[2]==z])
            if i+1<len(ends):
                b=ends[i+1]
                cells.append([(r,(D(b)-D(z))/(D(r[2])-D(r[1]))) for r in rows if r[1]<r[2] and r[1]<=z and b<=r[2]])
        L=[];T=[];ledger={}
        for c,component in enumerate("RGBA"):
            ray=one;light=zero;absorb={n:zero for n in LAYERS};rad={n:zero for n in LAYERS}
            for cell in filter(None,cells):
                opaque=[r for r,f in cell if r[3+c]==1.]
                if opaque:
                    share=ray/D(len(opaque))
                    for r in opaque:
                        absorb[r[0]]+=share
                        if c<3:
                            v=share*D(r[7+c]);rad[r[0]]+=v;light+=v
                    ray=zero;break
                terms=[(optical_tau(r[3+c]),r,f) for r,f in cell]
                tau=sum(t*f for t,r,f in terms);tr=(-tau).exp();scale=ray*((one-tr)/tau if tau else one)
                for t,r,f in terms:
                    absorb[r[0]]+=scale*t*f
                    if c<3:
                        v=scale*D(r[7+c])*(t/D(r[3+c]) if t else one)*f
                        rad[r[0]]+=v;light+=v
                ray*=tr
            product=one
            for r in rows:product*=one-D(r[3+c])
            assert abs(ray-product)<D("1e-190") and abs(sum(absorb.values())+product-1)<D("1e-189")
            T.append(product)
            if c<3:L.append(light)
            for n in LAYERS:
                ledger[f"abs.{n}.{component}"]=absorb[n]
                if c<3:ledger[f"rad.{n}.{component}"]=rad[n]
        return tuple(L),tuple(T),tuple(ledger[n] for n in LEDGERS)
def rounded(x):return round_native(Fraction(x)) if x else np.float32(0.)
def exposure(phase_rows,bgs,weights,named):
    with localcontext() as ctx:
        ctx.prec=200;den=D(sum(weights));n=7+(len(LEDGERS) if named else 0)
        if not any(phase_rows) and bgs is not None and all(np.array_equal(bgs[0].view(np.uint32),b.view(np.uint32)) for b in bgs):
            return tuple([np.float32(0.)]*3+[np.float32(1.)]*4+[np.float32(0.)]*(n-7)),tuple(bgs[0])+(np.float32(1.),),tuple(bgs[0]),tuple(bgs[0])
        total=[D(0)]*n;finish=[D(0)]*3;bavg=[D(0)]*3;center=None;unaffected=True
        for i,(r,w) in enumerate(zip(phase_rows,weights,strict=True)):
            L,T,ledger=optical(r,named)
            vals=(*L,*T,*ledger) if named else (*L,*T)
            for k,v in enumerate(vals):total[k]+=D(w)*v
            if bgs is not None:
                b=bgs[i]
                for c in range(3):
                    finish[c]+=D(w)*(L[c]+T[c]*D(float(b[c])));bavg[c]+=D(w)*D(float(b[c]))
                if i==len(weights)//2:center=tuple(rounded(L[c]+T[c]*D(float(b[c]))) for c in range(3))
                unaffected=unaffected and all(x==0 for x in L) and all(x==1 for x in T[:3])
        out=tuple(rounded(t/den) for t in total)
        if bgs is not None and unaffected and all(np.array_equal(bgs[0].view(np.uint32),b.view(np.uint32)) for b in bgs):
            pic=tuple(bgs[0])+(np.float32(1.),)
        else:pic=tuple(rounded(v/den) for v in finish)+(np.float32(1.),)
        naive=tuple(rounded(total[c]/den+total[3+c]/den*bavg[c]/den) for c in range(3))
        return out,pic,naive,center if center is not None else (np.float32(0.),)*3
def sdk_sources(src,shared):
    parts=[read_part(src["facility"] if shared else src["plate"][n],FACILITY_ORDER.index(n) if shared else 0,n) for n in LAYERS]
    return [a+b+c for a,b,c in zip(*(p[-2] for p in parts),strict=True)],[p[4] for p in parts]
def read_utility(path,named):
    with exr.File(str(path),separate_channels=True) as f:
        h=f.header();c=f.channels();names=NAMES+(LEDGERS if named else [])
        assert h["kimoDeepShutterProfile"]==MODEL and h["colorInteropID"]=="lin_rec709_scene" and set(c)==set(names)
        assert all(v.type()==exr.FLOAT and v.pLinear==n.startswith(("abs.","exposure.T")) for n,v in c.items())
        return np.stack([c[n].pixels for n in names],axis=-1),dict(h)
def compare(m,label,got,want):
    a=got.view(np.uint32);b=want.view(np.uint32);d=np.abs(a.astype(np.int64)-b.astype(np.int64));d[got==want]=0
    assert int(d.max())<=2,(label,int(d.max()),got.flat[d.argmax()],want.flat[d.argmax()])
    m[label+"_words"]=m.get(label+"_words",0)+got.size;m[label+"_exact"]=m.get(label+"_exact",0)+int(np.count_nonzero(a==b));m[label+"_max_ulps"]=max(m.get(label+"_max_ulps",0),int(d.max()))
def check(receipt,out,rows,weights,open_bin=0,close_bin=3,named=True,backing=True,shared=False,w=W,h=H):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert m==receipt["package"]["manifest"] and p==receipt["proof"] and m["rate"]==RATE and m["source_rate"]==SOURCE_RATE
    assert m["schema"]==SCHEMA and p["model"]==MODEL and m["exposure_response_sum"]==sum(weights)
    for name in ("manifest","provenance"):assert sha(out/(name+".json"))==receipt["package"][name+"_sha256"]
    metrics=dict(original_samples=0,max_stored_closure=0.,naive_covariance_error=0.,center_bin_only_error=0.)
    utils=[];pictures=[];naives=[];centers=[]
    for i,(ps,f,report) in enumerate(zip(rows,m["frames"],p["frames"],strict=True)):
        phase_data=[];back_data=[]
        for j,rep in zip(range(open_bin,close_bin),report["phases"],strict=True):
            phase=ps[j];rows_,audits=sdk_sources(phase,shared);phase_data.append(rows_)
            assert rep["source_frame"]==SOURCE_FIRST+i*K+j and rep["bin"]==j and rep["response_weight"]==weights[j-open_bin]
            assert all(a==r["consumed_original_raw"] for a,r in zip(audits,rep["sources"],strict=True))
            metrics["original_samples"]+=sum(a["samples"] for a in audits)
            if backing:back_data.append(read_rgb(phase["back"])[0].reshape(-1,3))
        values=[];beauty=[];naive=[];center=[]
        for x,r in enumerate(zip(*phase_data,strict=True)):
            v,b,n,c=exposure(r,[a[x] for a in back_data] if backing else None,weights,named)
            values.append(v);beauty.append(b);naive.append(n);center.append(c)
        vals=np.array(values,np.float32).reshape(h,w,-1);exp=np.array(beauty,np.float32).reshape(h,w,4)
        path=out/f["file"];got,hdr=read_utility(path,named);assert sha(path)==f["sha256"]
        assert hdr["kimoPlateFrame"]==FIRST+i and hdr["kimoPlateRateNum"]==RATE["num"] and hdr["kimoPlateRateDen"]==RATE["den"]
        names=NAMES+(LEDGERS if named else [])
        hh=hashlib.sha256()
        for y in range(h):
            for n in sorted(names):hh.update(got[y,:,names.index(n)].astype("<f4").tobytes())
        assert hh.hexdigest()==report["native_float_scanline_planes_f32le_sha256"]
        compare(metrics,"utility",got,vals);utils.append(got)
        if named:
            for c in "RGBA":
                closure=got[:,:,names.index("exposure.T"+c)].astype(np.float64)+sum(got[:,:,names.index(f"abs.{n}.{c}")].astype(np.float64) for n in LAYERS)
                metrics["max_stored_closure"]=max(metrics["max_stored_closure"],float(abs(closure-1).max()));assert abs(closure-1).max()<2e-7
            assert all(np.all(got[:,:,names.index(f"rad.Veil.{c}")]==0.) for c in "RGB")
        if backing:
            actual=read_beauty(out/"beauty"/f["file"]);compare(metrics,"beauty",actual,exp)
            n=np.array(naive,np.float32).reshape(h,w,3);c=np.array(center,np.float32).reshape(h,w,3)
            metrics["naive_covariance_error"]=max(metrics["naive_covariance_error"],float(abs(actual[:,:,:3].astype(np.float64)-n).max()))
            metrics["center_bin_only_error"]=max(metrics["center_bin_only_error"],float(abs(actual[:,:,:3].astype(np.float64)-c).max()))
            pictures.append(actual);naives.append(n);centers.append(c)
    assert metrics["original_samples"]==p["aggregate_original_samples"]
    return metrics,utils,pictures,naives,centers
def run(call,out):
    out.mkdir(parents=True,exist_ok=False);rows=[[phase_source(FIX,i,j) for j in range(K)] for i in range(2)]
    prior={f:sha(f) for r in rows for p in r for f in [*p["plate"].values(),p["back"],p["facility"]]}
    un=out/"uniform";q=request(rows,un);r=call(TOOL,**q);m,u,p,_,_=check(r,un,rows,(1,1,1))
    assert u[0][0,0,0]==np.float32(1/3) and u[0][0,0,1]==np.float32(-1/3) and p[0][0,0,0]==np.float32(1/3)
    assert u[0][0,6,3]==np.float32(1/3) and u[0][0,6,6]==np.float32(1/3)
    assert np.array_equal(p[0][0,4].view(np.uint32),np.array([-0.,.125,-0.,1.],np.float32).view(np.uint32))
    we=out/"weighted";a=call(TOOL,**request(rows,we,weights=(2,5,3)));wm,*_=check(a,we,rows,(2,5,3))
    su=out/"aligned-two-bins";a=call(TOOL,**request(rows,su,weights=(1,1),open_bin=1));sm,_,sp,_,_=check(a,su,rows,(1,1),open_bin=1)
    assert sp[0][0,1,0]==np.float32(.125)
    mp=out/"external-multipart";a=call(TOOL,**request(rows,mp,shared=True));mm,*_=check(a,mp,rows,(1,1,1),shared=True)
    for f in un.glob("frame_*.exr"):assert f.read_bytes()==(mp/f.name).read_bytes() and (un/"beauty"/f.name).read_bytes()==(mp/"beauty"/f.name).read_bytes()
    util=out/"utility-only";a=call(TOOL,**request(rows,util,named=False,backing=False));um,uu,*_=check(a,util,rows,(1,1,1),named=False,backing=False)
    assert not (util/"beauty").exists() and all(np.array_equal(x[:,:,:7].view(np.uint32),y.view(np.uint32)) for x,y in zip(u,uu,strict=True))
    saved={f:sha(f) for f in un.rglob("*") if f.is_file()};proj=call("get_project");hist=call("history_list");neg=[]
    def refuse(label,args,needle):
        try:call(TOOL,**args)
        except RuntimeError as e:assert any(n in str(e) for n in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(args["output_dir"])!=un:assert not Path(args["output_dir"]).exists()
        assert call("get_project")==proj and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"));neg.append(label)
    refuse("prior-output",q,"destination exists")
    for name,needle,edit in [
        ("zero-response","positive bounded integer response",lambda q:q.update(exposure_response_weights=[1,0,1])),
        ("unreduced-rate","exact reduced integer multiple",lambda q:q.update(source_rate=dict(num=144000,den=2002))),
        ("wrong-phase-frame","aligned phase bin clock mismatch",lambda q:q["frames"][1]["phases"][0].update(source_frame=123)),
        ("duplicate-phase-bin","aligned phase bin clock mismatch",lambda q:q["frames"][0]["phases"][1].update(bin=0)),
        ("missing-phase","every active phase bin",lambda q:q["frames"][0]["phases"].pop()),
        ("wrong-shutter-cut","aligned whole open bins",lambda q:q.update(shutter_close_bin=4)),
        ("cross-time-original","original path reused across time",lambda q:q["frames"][0]["phases"][1]["sources"].__setitem__(0,q["frames"][0]["phases"][0]["sources"][0])),
        ("cross-time-backing","backing path reused across time",lambda q:q["frames"][0]["phases"][1].update(opaque_background=q["frames"][0]["phases"][0]["opaque_background"])),
        ("stale-original","SHA256",lambda q:q["frames"][1]["phases"][-1]["sources"][0].update(sha256="0"*64)),
    ]:
        a=request(rows,out/name);edit(a);refuse(name,a,needle)
    for name,needle,background in [("physical-wrong-deep-clock","clock marker contradicts",False),("physical-missing-deep-clock","physically declared color",False),
        ("physical-wrong-backing-clock","backing original source clock",True),("physical-missing-backing-rate",("missing EXR attribute","missing header attribute","framesPerSecond"),True)]:
        src=rows[-1][-1]["back"] if background else rows[-1][-1]["plate"]["Core"]
        bad=out/(name+".exr")
        with exr.File(str(src),separate_channels=True) as f:
            h=f.header();c=f.channels()
            if name=="physical-missing-backing-rate":h.pop("framesPerSecond")
            elif name=="physical-missing-deep-clock":h.pop("kimoPlateRateNum")
            else:h["kimoPlateFrame"]=h["kimoPlateFrame"]+1
            exr.File(h,c).write(str(bad))
        a=request(rows,out/name);phase=a["frames"][-1]["phases"][-1]
        if background:phase["opaque_background"]=dict(path=str(bad),bytes=bad.stat().st_size,sha256=sha(bad))
        else:next(r for r in phase["sources"] if r["plate"]=="Core").update(source_path=str(bad),bytes=bad.stat().st_size,sha256=sha(bad))
        refuse(name,a,needle)
    assert all(sha(f)==x for f,x in (prior|saved).items())
    evidence=dict(sdk=exr.__version__,uniform=m,weighted=wm,aligned_two_bins=sm,external_multipart=mm,utility_only=um,
        temporal_hdr_cancellation_exact=True,analytical_held_bin_coverage_exact=True,correlated_backing_covariance_exact=True,refusals=neg)
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));return evidence
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

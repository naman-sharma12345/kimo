#!/usr/bin/env python3
"""ASWF OpenEXR original native light-group shot + exact rational IEEE oracle.
Independently integrate edited original chromatic samples through a separately
authored holdout, with 200 decimal digit optical cell reconstruction.
"""
import argparse
from decimal import Decimal, localcontext
from fractions import Fraction
from functools import lru_cache
import hashlib
import json
from pathlib import Path
import sys
import tempfile

import numpy as np
import OpenEXR as exr
from chromatic_object_grade_reference import ROOT,FIRST,RATE,rec,write,read_rgb,write_background
from deep_delivery_reference import load,proof,bits,raw_attrs,sha,request as delivery
from deep_light_groups_reference import round_fraction_f32,MIN_GAIN,PRODUCT_GAIN,TINY,NEXT_ONE,MAX
from chromatic_density_reference import selection_ids,selected_mask
from chromatic_contributions_reference import no_rgb,read_original
from chromatic_finish_reference import read_beauty
from deep_object_sequence_reference import replay, manifest

TOOL="reweight_verified_chromatic_deep_light_group_sequence"
MODEL="reviewed_selected_native_chromatic_deep_light_groups_v1"
CONTRACT="reviewed_disjoint_component_associated_contributions_in_beauty"
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_light_group_shot"
W,H=8,2
NAMES=("fill","key","rim")
BASE=("A","AB","AG","AR","B","G","R","Z","ZBack","objectid0","objectid1")
SELECT=[dict(asset="hero",material="red")]
GAINS={"fill":(0.,.5,1.),"key":(0.,1.5,MIN_GAIN),"rim":(1.,1.,1.)}
UNITY={g:(1.,1.,1.) for g in NAMES}
STOCK_GAINS={"fill":(1.15,.5,2.),"key":(.3,1.75,.2),"rim":(1.,1.,1.)}


def rec_light(z,b,alpha,rgb,identity,fill,key,rim=(0.,)*3):
    return rec(z,b,alpha,rgb,identity),(fill,key,rim)


def author(path,grid,w=W,h=H,i=0,omit=None,extra_alpha=False):
    with tempfile.TemporaryDirectory() as temp:
        base=Path(temp)/"original.exr"
        write(base,[[row[0] for row in p] for p in grid],w,h,i)
        with exr.File(str(base),separate_channels=True) as f:
            channels=f.channels();hdr=f.header()
            for group,n in enumerate(NAMES):
                for c,ch in enumerate("RGB"):
                    a=np.empty((h,w),object)
                    for j,p in enumerate(grid):
                        a.flat[j]=np.array([r[1][group][c] for r in p],np.float32) if p else None
                    name=f"{n}.{ch}"
                    if name!=omit:channels[name]=exr.Channel(name,a,1,1,False)
            if extra_alpha:
                channels["key.AR"]=exr.Channel("key.AR",channels["AR"].pixels.copy(),1,1,True)
            exr.File(hdr,channels).write(str(path))


def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    clear=(0.,)*4;black=(0.,)*3
    cases=[
      # Co-located large signed light groups cancel in the baseline residual.
      [rec_light(1,5,(.2,.5,.75,.25),(1.,.5,.125),0,(-MAX,.125,.125),(MAX,.25,.5))],
      [rec_light(1,1,(1.,.25,0.,.5),(.5,.75,.25),1,(.25,.125,.125),(.125,.5,.0625)),
       rec_light(2,6,(.25,.75,.5,.875),(1.5,.5,.25),0,(.25,.125,.0625),(.75,.25,.0625),(.125,.0625,0.))],
      [rec_light(3,3,(1.,1.,.5,.5),(.25,.5,1.),0,(0.,.125,.25),(.125,.25,.5)),
       rec_light(3,3,(1.,.5,1.,1.),(.5,.25,.5),1,(.125,.0625,.125),(.25,.125,.0625))],
      [rec_light(1,1,clear,(-0.,0.,-.0),0,(-0.,.0,-0.),(.0,-0.,-0.))],
      [rec_light(1,1,clear,(1.,NEXT_ONE,1.),0,(2.**-24,-2.**-24,TINY),(2.**-60,2.**-60,-TINY))],
      [],
      [rec_light(1,1,(1.,1.,1.,1.),(.25,.5,.75),1,(.125,.125,.125),(.125,.25,.5)),
       rec_light(4,4,clear,(.25,-.25,1.5),0,(.125,-.5,.75),(.125,.25,.5))],
      [rec_light(2,2,clear,(0.,0.,0.),0,(NEXT_ONE,-NEXT_ONE,TINY),(TINY,-TINY,-TINY))]
    ]
    # Put a separate exact product midpoint witness in a fixture not tied
    # to the usual gains. The native exact-rounded group and direct beauty
    # terms are both compared to rational values.
    for i in range(2):
        grid=[cases[(j+i)%len(cases)] for j in range(W*H)]
        if i:grid=[list(reversed(p)) for p in grid]
        author(folder/f"light-{i}.exr",grid,i=i)
    hidden=[[rec_light(1,1,(1.,)*4,(.25,.25,.25),1,black,black),
             rec_light(4,4,clear,(.5,.5,.5),0,black,(MAX,0.,0.))]]+[[]]*(W*H-1)
    author(folder/"overflow.exr",hidden)
    author(folder/"missing-group.exr",[cases[j%8] for j in range(W*H)],omit="rim.B")
    author(folder/"local-alpha.exr",[cases[j%8] for j in range(W*H)],extra_alpha=True)
    author(folder/"product.exr",[cases[-1]]+[[]]*(W*H-1))


def request(sources,out,gains=GAINS,w=W,h=H,tile=None,compression="zips"):
    q=delivery(sources,out,w,h,tile=tile,compression=compression)
    del q["gain_rgb"]
    q.update(selection=[dict(x) for x in SELECT],additive_group_contract=CONTRACT,
             groups=[dict(name=n,gain_rgb=list(gains[n])) for n in reversed(NAMES)])
    return q


def group_proof(spec,a,ids):
    original=proof(spec,a,ids);yes=hashlib.sha256();no=hashlib.sha256()
    for i,p in enumerate(a["A"].flat):
        if p is None:continue
        mask=selected_mask(a,i,ids)
        for j,picked in enumerate(mask):
            h=yes if picked else no
            for name in NAMES:
                for c in "RGB":h.update(bits(a[f"{name}.{c}"].flat[i][j],exr.FLOAT))
    original.update(selected_group_rgb_bytes_sha256=yes.hexdigest(),unselected_group_rgb_bytes_sha256=no.hexdigest())
    return original


@lru_cache(maxsize=65536)
def rounded(value,negative_zero=False):
    return round_fraction_f32(value,negative_zero)


def exact_transform(path,gains):
    spec,a,_=load(path);ids=selection_ids(path,SELECT)
    changed={n:v.copy() for n,v in a.items()}
    before=group_proof(spec,a,ids)
    for i,px in enumerate(a["A"].flat):
        if px is None:continue
        mask=selected_mask(a,i,ids)
        if not mask.any():continue
        for c,name in enumerate("RGB"):
            b=a[name].flat[i].copy()
            v={n:a[f"{n}.{name}"].flat[i].copy() for n in NAMES}
            for j,p in enumerate(mask):
                if not p:continue
                original=Fraction(float(b[j]));delta=Fraction(0)
                for n in NAMES:
                    old=float(v[n][j]);gain=float(gains[n][c])
                    if gain==1.:continue
                    exact=Fraction(old)*Fraction(gain)
                    delta+=exact-Fraction(old)
                    v[n][j]=np.float32(0.) if gain==0. else rounded(exact,bool(np.signbit(old)))
                if delta:b[j]=rounded(original+delta)
            changed[name].flat[i]=b
            for n in NAMES:changed[f"{n}.{name}"].flat[i]=v[n]
    return spec,changed,ids,before,group_proof(spec,changed,ids)


def check(response,out,sources,gains):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert m==response["package"]["manifest"] and p==response["proof"]
    assert p["model"]==MODEL and p["additive_group_contract"]==CONTRACT
    assert [v["name"] for v in p["groups"]]==list(NAMES)
    for k in ("manifest","provenance"):assert sha(out/(k+".json"))==response["package"][k+"_sha256"]
    metrics=dict(native_words_exact=0,unchanged_optical_words=0,modified_words=0,selected_samples=0,unselected_samples=0,unselected_group_words=0)
    delivered=[]
    for src,row,report in zip(sources,m["frames"],p["frames"],strict=True):
        path=out/row["file"];assert sha(path)==row["sha256"] and path.stat().st_size==row["bytes"]
        spec,want,ids,before,expected=exact_transform(src,gains)
        actual_spec,actual,_=load(path);assert actual_spec==spec
        original_spec,original,_=load(src);assert original_spec==spec
        raw=group_proof(spec,actual,ids)
        assert before==report["original_raw"]
        assert expected==raw==report["expected_edited_raw"]==report["reopened_edited_raw"]
        assert raw["unselected_group_rgb_bytes_sha256"]==before["unselected_group_rgb_bytes_sha256"]
        assert raw["unselected_rgb_bytes_sha256"]==before["unselected_rgb_bytes_sha256"]
        orig_header=raw_attrs(src);new_header=raw_attrs(path)
        for name in (b"channels",b"idManifest",b"colorInteropID",b"chromaticities",b"whiteLuminance",
                     b"kimoPlateFrame",b"kimoPlateRateNum",b"kimoPlateRateDen",b"framesPerSecond",b"kimoDeepChromatic",b"kimoAlphaMode"):
            assert orig_header[name]==new_header[name],name
        assert hashlib.sha256(orig_header[b"idManifest"][1]).hexdigest()==report["id_manifest_original_compressed_attribute_sha256"]
        for n,kind in spec.items():
            for a,b,c in zip(original[n].flat,actual[n].flat,want[n].flat,strict=True):
                if a is None:assert b is None and c is None;continue
                assert len(a)==len(b)==len(c)
                assert bits(b,kind[0])==bits(c,kind[0]),(n,a,b,c)
                metrics["native_words_exact"]+=len(b)
                if n in BASE and n not in "RGB":
                    assert bits(a,kind[0])==bits(b,kind[0])
                    metrics["unchanged_optical_words"]+=len(b)
                else:
                    dt={exr.FLOAT:np.uint32,exr.HALF:np.uint16,exr.UINT:np.uint32}[kind[0]]
                    metrics["modified_words"]+=int(np.count_nonzero(a.view(dt)!=b.view(dt)))
                if "." in n and gains[n.split(".")[0]]["RGB".index(n[-1])]==1.:
                    assert bits(a,kind[0])==bits(b,kind[0])
        metrics["selected_samples"]+=before["selected_records"]
        unselected=before["sample_records"]-before["selected_records"]
        metrics["unselected_samples"]+=unselected;metrics["unselected_group_words"]+=unselected*len(NAMES)*3
        delivered.append(path)
    return metrics,delivered


def projection(call,src,out):
    # Native exact channel extraction, explicitly retaining shot registration,
    # color/association and complete paired manifest, rather than SDK
    # re-authoring or baking the edited optical samples into flat RGB.
    call("extract_deep_channels",source_path=str(src),path=str(out),channels=list(BASE),
         id_manifest_policy="preserve",preserve_color_metadata=True,compression="zips",
         metadata_keys=["kimoDeepChromatic","kimoAlphaMode","kimoPlateFrame","kimoPlateRateNum","kimoPlateRateDen","framesPerSecond"])
    orig_spec,orig,_=load(src);actual_spec,actual,_=load(out)
    assert set(actual)==set(BASE)
    for name in BASE:
        assert actual_spec[name]==orig_spec[name]
        for a,b in zip(orig[name].flat,actual[name].flat,strict=True):
            if a is None:assert b is None
            else:assert bits(a,orig_spec[name][0])==bits(b,orig_spec[name][0])
    assert raw_attrs(src)[b"idManifest"]==raw_attrs(out)[b"idManifest"]
    return out


def finish_request(core,veil,backs,dest,w,h):
    q=dict(output_dir=str(dest),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,
        association="component_associated_scene_linear",overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",
        plates=[dict(name=n,role=role,id_channel="objectid0",id_high_channel="objectid1") for n,role in (("Core","beauty"),("Veil","holdout"))],frames=[])
    for i,(p,v,b) in enumerate(zip(core,veil,backs,strict=True)):
        q["frames"].append(dict(frame=FIRST+i,sources=[dict(plate=n,source_path=str(f),bytes=f.stat().st_size,sha256=sha(f)) for n,f in (("Core",p),("Veil",v))],
            opaque_background=dict(path=str(b),bytes=b.stat().st_size,sha256=sha(b))))
    return q


@lru_cache(maxsize=65536)
def optical_tau(alpha):
    # Called inside the explicit 200-digit Decimal context.
    return -(Decimal(1)-Decimal(alpha)).ln()


def decimal_optical(rows,bg,rounder=round_fraction_f32):
    if not rows:return np.float32(bg[0]),np.float32(bg[1]),np.float32(bg[2]),np.float32(1.)
    ends=sorted({z for r in rows for z in r[1:3]})
    cells=[]
    with localcontext() as ctx:
        ctx.prec=200
        one=Decimal(1)
        for j,z in enumerate(ends):
            cells.append([(r,one) for r in rows if r[1]==r[2]==z])
            if j+1<len(ends):
                b=ends[j+1]
                cells.append([(r,(Decimal(b)-Decimal(z))/(Decimal(r[2])-Decimal(r[1]))) for r in rows if r[1]<r[2] and r[1]<=z and b<=r[2]])
        rgb=[]
        for c in range(3):
            ray=one;light=Decimal(0)
            for cell in filter(None,cells):
                opaque=[r for r,f in cell if r[3+c]==1.]
                if opaque:
                    light+=ray*sum(Decimal(r[7+c]) for r in opaque)/Decimal(len(opaque));ray=Decimal(0);break
                terms=[(optical_tau(r[3+c]),r,f) for r,f in cell]
                tau=sum(t*f for t,r,f in terms)
                src=sum(Decimal(r[7+c])*(t/Decimal(r[3+c]) if t else one)*f for t,r,f in terms)
                tr=(-tau).exp()
                light+=ray*src*((one-tr)/tau if tau else one);ray*=tr
            light+=ray*Decimal(float(bg[c]))
            rgb.append(rounder(Fraction(light)))
        return (*rgb,np.float32(1.))


def finish(call,core,veil,backs,dest,w,h):
    r=call("render_verified_chromatic_deep_contribution_sequence",**finish_request(core,veil,backs,dest,w,h))
    m=r["package"]["manifest"];actual=[];metrics=dict(words=0,bit_exact=0,max_ulps=0)
    for p,v,b,frame in zip(core,veil,backs,m["frames"],strict=True):
        a=read_original(p,"Core")[0];haze=read_original(v,"Veil")[0];bg=read_rgb(b)[0].reshape(-1,3)
        expected=np.array([decimal_optical(x+y,z) for x,y,z in zip(a,haze,bg,strict=True)],np.float32).reshape(h,w,4)
        rgb=read_beauty(dest/"beauty"/frame["file"])
        aa=rgb.view(np.uint32);bb=expected.view(np.uint32)
        dist=np.abs(aa.astype(np.int64)-bb.astype(np.int64));dist[rgb==expected]=0
        assert int(dist.max())<=2,(int(dist.max()),rgb.flat[dist.argmax()],expected.flat[dist.argmax()])
        metrics["max_ulps"]=max(metrics["max_ulps"],int(dist.max()));metrics["words"]+=rgb.size
        metrics["bit_exact"]+=int(np.count_nonzero(aa==bb));actual.append(rgb)
    return r,actual,metrics


def assert_transmission_equal(a,b,ra,rb):
    ma=ra["package"]["manifest"];mb=rb["package"]["manifest"]
    for x,y in zip(ma["frames"],mb["frames"],strict=True):
        with exr.File(str(a/x["file"]),separate_channels=True) as f,exr.File(str(b/y["file"]),separate_channels=True) as g:
            ca,cb=f.channels(),g.channels()
            for c in "RGBA":
                name="ray.T"+c
                assert np.array_equal(ca[name].pixels.view(np.uint32),cb[name].pixels.view(np.uint32))


def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[FIX/"light-0.exr",FIX/"light-1.exr"]
    prior={p:sha(p) for p in src}
    result=out/"native-shot";q=request(src,result,tile=[5,3]);r=call(TOOL,**q);m,edited=check(r,result,src,GAINS)
    uni=out/"unity";u=call(TOOL,**request(src,uni,UNITY,compression="none"));um,_=check(u,uni,src,UNITY)
    assert um["modified_words"]==0
    gains=dict(UNITY,fill=(PRODUCT_GAIN,PRODUCT_GAIN,MIN_GAIN))
    prod=out/"product";f=[FIX/"product.exr"];po=call(TOOL,**request(f,prod,gains));pm,_=check(po,prod,f,gains)
    before=call("get_project");history=call("history_list");existing={p:sha(p) for p in result.rglob("*") if p.is_file()}
    refusals=[]
    def refuse(label,request,needle):
        try:call(TOOL,**request)
        except RuntimeError as e:assert any(v in str(e) for v in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(request["output_dir"])!=result:assert not Path(request["output_dir"]).exists()
        assert call("get_project")==before and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
        refusals.append(label)
    refuse("prior-package",q,"exists")
    refuse("hidden-overflow",request([FIX/"overflow.exr"],out/"overflow",dict(UNITY,key=(2.,1.,1.))),"finite FLOAT")
    refuse("missing-group",request([FIX/"missing-group.exr"],out/"missing"),("exactly native","complete reviewed original"))
    refuse("local-alpha",request([FIX/"local-alpha.exr"],out/"local-alpha"),("exactly native","ambiguous AOV"))
    for label,needle,mut in [
        ("wrong-contract","explicit reviewed disjoint",lambda q:q.update(additive_group_contract="unknown")),
        ("duplicate-group","uniquely named",lambda q:q["groups"].append(q["groups"][0])),
        ("omitted-group","exactly native",lambda q:q["groups"].pop()),
        ("nonexistent-material","absent from IDManifest",lambda q:q["selection"][0].update(material="missing")),
        ("stale-final-frame","SHA256",lambda q:q["frames"][-1].update(sha256="0"*64)),
        ("partial-material","every exact component",lambda q:q["selection"][0].pop("material"))
    ]:
        bad=request(src,out/label);mut(bad);refuse(label,bad,needle)
    # A reviewed new frame hash still cannot change dictionary semantics,
    # introduce an unknown native high word, or hide nonfinite recorded light.
    for label,needle in [("late-remap","semantics changed"),("unknown-paired-word","undeclared sample identity"),
                         ("hidden-nonfinite","nonfinite"),("native-half-group","native FLOAT RGB")]:
        modified=out/(label+".exr")
        original_path=src[1] if label=="late-remap" else FIX/"overflow.exr"
        with exr.File(str(original_path),separate_channels=True) as f:
            hdr=f.header();ch=f.channels()
            if label=="late-remap":hdr["idManifest"]=manifest(changed=True)
            else:
                channel={"unknown-paired-word":"objectid1","hidden-nonfinite":"key.B","native-half-group":"rim.R"}[label]
                plane=ch[channel].pixels.copy()
                for i,v in enumerate(plane.flat):
                    if v is None:continue
                    q=v.copy()
                    if label=="native-half-group":q=q.astype(np.float16)
                    elif label=="unknown-paired-word":q[-1]=0x11119999
                    else:q[-1]=np.nan
                    plane.flat[i]=q
                ch[channel]=exr.Channel(channel,plane,1,1,ch[channel].pLinear)
            exr.File(hdr,ch).write(str(modified))
        paths=[src[0],modified] if label=="late-remap" else [modified]
        refuse(label,request(paths,out/label,UNITY),needle)
    assert all(sha(p)==v for p,v in (prior|existing).items())
    # Actual native projection + chromatic recomposite, including another
    # independently authored original absorber, with separate optical oracle.
    backs=[];veil=[];before_core=[];after_core=[]
    for i,(src_path,dst_path) in enumerate(zip(src,edited,strict=True)):
        before_core.append(projection(call,src_path,out/f"before-core-{i}.exr"))
        after_core.append(projection(call,dst_path,out/f"after-core-{i}.exr"))
        bg=out/f"back-{i}.exr";back=np.empty((H,W,3),np.float32);back[:]=(.25,.125,.5)
        write_background(bg,back,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i));backs.append(bg)
        vv=out/f"veil-{i}.exr"
        raw=out/f"veil-raw-{i}.exr"
        write(raw,[[rec(2.5,4.5,(.25,.5,.75,.125),(0.,0.,0.),1)] if j%2 else [] for j in range(W*H)],W,H,i)
        no_rgb(raw,vv);veil.append(vv)
    ra,_,opt_a=finish(call,before_core,veil,backs,out/"before-finished",W,H)
    rb,_,opt_b=finish(call,after_core,veil,backs,out/"after-finished",W,H)
    assert_transmission_equal(out/"before-finished",out/"after-finished",ra,rb)
    stats=dict(sdk=exr.__version__,edited=m,unity=um,rational_product=pm,refusals=refusals,original_optics=opt_a,edited_optics=opt_b)

    (out/"evidence.json").write_text(json.dumps(stats,indent=2))
    return stats

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

#!/usr/bin/env python3
"""Independent official OpenEXR SDK author/read + additive rational oracle.
Generate fixtures with --generate DIR; run actual Kimo MCP --mcp EXE --out DIR.
No SDK is required by the native engine.
"""
import argparse
import copy
from fractions import Fraction
import json
import math
import os
from pathlib import Path
import sys
import numpy as np
import OpenEXR as exr
from chromatic_deep_merge import ROOT,FIXTURES,MAX,sha,attrs,read
from chromatic_stack_reference import optical_component
from deep_manifest_reference import group
from deep_manifest_copy import fields

W,H=6,2
IDS=(0x80000001ffffffff,0x80000002ffffffff,0x70000001abcdef01)
NAMES=("A","Z","ZBack","R","G","B","key.R","key.G","key.B","fill.R","fill.G","fill.B","objectid0","objectid1","utility.half")
DTYPES={n:np.float32 for n in NAMES};DTYPES.update(A=np.float16,ZBack=np.float16,objectid0=np.uint32,objectid1=np.uint32);DTYPES["utility.half"]=np.float16
FLAGS={n:n in ("A","objectid0","objectid1","utility.half") for n in NAMES}
ROUTE={"r":"R","g":"G","b":"B","a":"A"}
GROUPS=[dict(channels={c:f"key.{c.upper()}" for c in "rgb"},gain=[0.,1.5,1e-20]),dict(channels={c:f"fill.{c.upper()}" for c in "rgb"},gain=[0.,.5,1.])]
UNITY=[dict(channels=g["channels"],gain=[1.,1.,1.]) for g in GROUPS]
MODEL="reviewed_additive_associated_deep_light_groups_v1"

# Deliberately unsorted samples, overlapping volumes, simultaneous opaque
# points, zero-alpha emission, paired IDs sharing their low word, HDR signed
# light group cancellation, tiny gain, signed zero, arbitrary HALF utility.
def s(z,b,a,p,k,f,ident=0,word=0x7e13):return (z,b,a,p,k,f,IDS[ident],word)
GRID=[
 [s(4,4,.5,(.5,1.,-.125),(.25,.5,.125),(.125,.25,0.),1,0x8000),
  s(1,5,.75,(.875,.5,.25),(.625,.25,.125),(.125,.125,.0625),0),
  s(2,6,.5,(.25,-.125,.375),(.125,-.25,.25),(.0625,.125,.03125),2,0x3c00)],
 [s(1,1,1.,(2.,.5,1.),(1.,.25,.25),(.5,.125,.5),0),s(1,1,1.,(.5,2.,.25),(.125,.5,.125),(.25,.75,.0625),1)],
 [s(2,2,0.,(1.,.5,.5),(MAX,.25,.5),(-MAX,.125,0.),0)],
 [],
 [s(1,1,0.,(-0.,0.,-.0),(-0.,.0,-0.),(.0,-0.,-0.),1,0x8000)],
 [s(1,3,.25,(.25,.375,.5),(.125,.25,.125),(.0625,.125,.125),2),s(2,2,0.,(-.125,.25,.5),(-.0625,.125,.25),(0.,.0625,.125),0)],
 [s(3,3,1.,(-.25,1.,.5),(-.125,.75,.25),(.0625,.125,.125),1)],
 [],
 [s(1,4,.5,(.125,.5,.25),(.0625,.125,.125),(.03125,.125,.0625),0),s(2,5,.75,(.5,.25,.125),(.25,.125,.0625),(.125,.0625,.03125),1)],
 [],[],
 [s(2,2,0.,(.25,-.5,2.),(.125,-.25,1.),(.0625,-.125,.5),2,0x7fff)],
]
def id_manifest():
    m=exr.IDManifest();m.add(group(["objectid0","objectid1"],["asset"],"id2",[(IDS[0],["hero"]),(IDS[1],["prop"]),(IDS[2],["set"])],exr.LIFETIME_SHOT));return m

def header(w=W,h=H,origin=(-2,3),display=None,compression=exr.NO_COMPRESSION,tile=None,manifest=True):
    if display is None:display=(origin,(origin[0]+w-1,origin[1]+h-1))
    out=dict(type=exr.deeptile if tile else exr.deepscanline,compression=compression,
        dataWindow=(np.array(origin,np.int32),np.array([origin[0]+w-1,origin[1]+h-1],np.int32)),
        displayWindow=tuple(np.array(a,np.int32) for a in display),colorInteropID="lin_rec709_scene",
        ocioColorSpace="Linear Rec.709",chromaticities=(.64,.33,.30,.60,.15,.06,.3127,.329),whiteLuminance=100.,
        adoptedNeutral=np.array([.3127,.329],np.float32),worldToCamera=np.eye(4,dtype=np.float32),
        worldToNDC=np.diag([2.,2.,1.,1.]).astype(np.float32),kimoAlphaMode="associated")
    if manifest:out["idManifest"]=id_manifest()
    if tile:
        d=exr.TileDescription();d.xSize,d.ySize=tile;d.mode=exr.ONE_LEVEL;d.roundingMode=exr.ROUND_DOWN;out["tiles"]=d
    return out

def channel_arrays(grid,w=W,h=H):
    ch={n:np.empty((h,w),object) for n in NAMES}
    for i,pix in enumerate(grid):
        for n in NAMES:
            if not pix:ch[n].flat[i]=None;continue
            if n=="A":v=[p[2] for p in pix]
            elif n=="Z":v=[p[0] for p in pix]
            elif n=="ZBack":v=[p[1] for p in pix]
            elif n in "RGB":v=[p[3]["RGB".index(n)] for p in pix]
            elif n.startswith("key."):v=[p[4]["RGB".index(n[-1])] for p in pix]
            elif n.startswith("fill."):v=[p[5]["RGB".index(n[-1])] for p in pix]
            elif n=="objectid0":v=[p[6]&0xffffffff for p in pix]
            elif n=="objectid1":v=[p[6]>>32 for p in pix]
            else:ch[n].flat[i]=np.array([p[7] for p in pix],np.uint16).view(np.float16);continue
            ch[n].flat[i]=np.array(v,DTYPES[n])
    return ch

def emit(path,head,ch,flags=FLAGS):
    exr.File(head,{n:exr.Channel(n,a,1,1,flags.get(n,True)) for n,a in ch.items()}).write(str(path))

def generate(out):
    out.mkdir(parents=True,exist_ok=True)
    for label,tile,comp in [("scan",None,exr.NO_COMPRESSION),("tile",(4,1),exr.ZIPS_COMPRESSION)]:
        h=header(display=((-3,2),(4,5)),compression=comp,tile=tile);h["studio.note"]="Reviewed additive key and fill groups"
        emit(out/f"deep_light_groups_{label}.exr",h,channel_arrays(GRID))

def request(src,dst,groups=GROUPS,**kw):
    return dict(source_path=str(src),path=str(dst),sha256=sha(src),association="scalar_associated_scene_linear",
        additive_group_contract="reviewed_disjoint_additive_contributions_in_beauty",opacity_channel="A",beauty={c:c.upper() for c in "rgb"},groups=groups,**kw)

def word(a):return a.view(np.uint16 if a.dtype==np.float16 else np.uint32)
def expect(ch,groups):
    # Exact rational arithmetic over the original stored IEEE values and
    # binary64 gain; independent of the native floating expansion. One
    # output conversion to f32 (all fixture results away from double ties).
    result={n:a[0].copy() for n,a in ch.items()}
    for i,ds in enumerate(ch["A"][0].flat):
        if ds is None:continue
        for c,name in enumerate("RGB"):
            p=ch[name][0].flat[i];new=p.copy()
            for j,x in enumerate(p):
                exact=Fraction.from_float(float(x));delta=False
                for g in groups:
                    n=g["channels"][name.lower()];gain=g["gain"][c];v=float(ch[n][0].flat[i][j]);term=(Fraction.from_float(gain)-1)*Fraction.from_float(v)
                    exact+=term;delta|=bool(term)
                if delta:new[j]=np.float32(float(exact))
            result[name].flat[i]=new
            for g in groups:
                n=g["channels"][name.lower()];gain=g["gain"][c];v=ch[n][0].flat[i]
                if gain==1.:continue
                result[n].flat[i]=np.zeros_like(v) if gain==0. else np.array([np.float32(float(Fraction.from_float(gain)*Fraction.from_float(float(q)))) if q!=0. else np.float32(float(q)*gain) for q in v],np.float32)
    return result

def verify_native(src,dst,expected,groups):
    hs,orig=read(src);hd,got=read(dst);assert hd["kimoAlphaMode"]=="associated"
    assert json.loads(hd["kimoDeepLightGroups"])["model"]==MODEL
    assert set(orig)==set(got)==set(expected)
    h0,h1=attrs(src),attrs(dst)
    for name in (b"dataWindow",b"displayWindow",b"pixelAspectRatio",b"screenWindowWidth",b"screenWindowCenter",b"colorInteropID",b"ocioColorSpace",b"chromaticities",b"whiteLuminance",b"adoptedNeutral",b"worldToCamera",b"worldToNDC",b"idManifest",b"studio.note"):
        if name in h0:assert h0[name]==h1[name],name
    if "idManifest" in hs:assert fields(src)==fields(dst)
    sample_words=unchanged=modified=0
    edited=set("RGB")|{n for g in groups for n in g["channels"].values()}
    for n,(a,typ,flag) in got.items():
        assert (typ,flag)==orig[n][1:]
        for j,(old,v,want) in enumerate(zip(orig[n][0].flat,a.flat,expected[n].flat)):
            if old is None:assert v is None and want is None;continue
            assert v.dtype==want.dtype and len(v)==len(old)
            assert np.array_equal(word(v),word(want)),(n,j,word(v),word(want))
            sample_words+=len(v);count=int(np.count_nonzero(word(v)!=word(old)));modified+=count
            if n not in edited:assert count==0;unchanged+=len(v)
    return sample_words,unchanged,modified

def flat_oracle(expected):
    shape=expected["A"].shape;out=np.zeros((*shape,4),np.float32)
    for i,a in enumerate(expected["A"].flat):
        if a is None:continue
        records=[tuple(float(expected[n].flat[i][j]) for n in ("Z","ZBack","R","G","B","A")) for j in range(len(a))]
        rgb=[optical_component(records,5,k)[0] for k in (2,3,4)]
        alpha=optical_component(records,5,None)[1]
        out.reshape(-1,4)[i]=[*rgb,alpha]
    return out

def flatten(call,src,dst):
    call("flatten_deep_exr",source_path=str(src),path=str(dst),source_channels=ROUTE)
    with exr.File(str(dst),separate_channels=True) as f:return np.stack([f.channels()[n].pixels for n in "RGBA"],axis=-1)

def run(call,out,fixtures=FIXTURES):
    out.mkdir(parents=True,exist_ok=False);src=fixtures/"deep_light_groups_scan.exr";tile=fixtures/"deep_light_groups_tile.exr"
    originals={p:sha(p) for p in (src,tile)};records=[]
    def op(q,ok=True):
        try:r=call("reweight_deep_light_groups",**q)
        except RuntimeError as e:
            assert not ok,e;records.append(dict(args=q,error=str(e)));return None
        assert ok,(q,r);records.append(dict(args=q,result=r));return r
    total_words=unchanged=changed=0;max_flat=0.;outputs=[]
    for i,(p,groups,output_tile) in enumerate([(src,GROUPS,None),(tile,GROUPS,[4,1]),(src,UNITY,None),(src,list(reversed(GROUPS)),None)]):
        dst=out/f"result-{i}.exr";h,ch=read(p);expected=expect(ch,groups)
        args=request(p,dst,groups,metadata_keys=["studio.note"],compression="zips" if output_tile else "none")
        if output_tile:args["tile_size"]=output_tile
        r=op(args);assert sha(dst)==r["sha256"] and r["native_opacity_depth_ID_and_unedited_bits_preserved"]
        assert r["id_manifest"]["original_attribute_bytes_preserved"]
        words,keep,edit=verify_native(p,dst,expected,groups);total_words+=words;unchanged+=keep;changed+=edit
        if groups==UNITY:assert edit==0
        else:
            assert expected["R"].flat[2][0]==1. and expected["B"].flat[2][0]==np.float32(5e-21)
        got=flatten(call,dst,out/f"flat-{i}.exr");want=flat_oracle(expected);err=float(np.max(np.abs(got.astype(np.float64)-want)))
        assert err<=2e-6,(i,err,got,want);max_flat=max(max_flat,err);outputs.append(dst)
    assert sha(outputs[0])==sha(outputs[3]),"group request ordering should not alter output bytes"
    before={p:sha(p) for p in outputs};bad=[]
    base=request(src,out/"rejected.exr",metadata_keys=["studio.note"])
    for key,val in [("sha256","0"*64),("association","straight"),("additive_group_contract","unknown"),("opacity_channel","key.A"),("groups",[]),("groups",GROUPS+[GROUPS[0]]),("groups",[dict(channels=GROUPS[0]["channels"],gain=[2.,1.,1.])]),("groups",[dict(channels=GROUPS[0]["channels"],gain=[-1.,1.,1.])]),("beauty",GROUPS[0]["channels"]),("metadata_keys",[]),("metadata_keys",["idManifest"]),("source_part_index",1),("path",str(outputs[0])),("path",str(src))]:
        q=copy.deepcopy(base);q[key]=val;bad.append(q)
    # Source-level invalid declarations and late bad selected values. All
    # malformed negatives remain genuine independently SDK-authored files.
    h,ch=read(src)
    for fault in ("nonfinite","bad_opacity","negative_depth","local_alpha","component","straight","wrong_color","wrong_chroma","missing_white","unknown_header","half","bad_pLinear"):
        hh=header(display=((-3,2),(4,5)));hh["studio.note"]="Reviewed additive key and fill groups";cc=channel_arrays(GRID);flags=dict(FLAGS)
        if fault=="nonfinite":cc["key.R"].flat[-1][0]=np.nan
        elif fault=="bad_opacity":cc["A"].flat[-1][0]=1.5
        elif fault=="negative_depth":cc["Z"].flat[-1][0]=-1.
        elif fault=="local_alpha":cc["key.A"]=cc["A"]
        elif fault=="component":cc["AR"]=cc["A"]
        elif fault=="straight":hh["kimoAlphaMode"]="straight"
        elif fault=="wrong_color":hh["colorInteropID"]="srgb_rec709_display"
        elif fault=="wrong_chroma":hh["chromaticities"]=(.64,.33,.31,.60,.15,.06,.3127,.329)
        elif fault=="missing_white":del hh["whiteLuminance"]
        elif fault=="unknown_header":hh["focalLength"]=70.
        elif fault=="half":
            for j,v in enumerate(cc["key.G"].flat):
                if v is not None:cc["key.G"].flat[j]=v.astype(np.float16)
        elif fault=="bad_pLinear":flags["key.R"]=True
        p=out/f"fault-{fault}.exr";emit(p,hh,cc,flags);bad.append(request(p,out/f"reject-{fault}.exr",metadata_keys=["studio.note"]))
    for q in bad:
        p=Path(q["path"]);old=sha(p) if p.is_file() else None;op(q,False);assert (sha(p) if p.is_file() else None)==old
    assert all(sha(p)==v for p,v in originals.items()) and all(sha(p)==v for p,v in before.items());assert not list(out.glob(".kimo-render-*"))
    result=dict(sdk=exr.__version__,accepted=sum("result" in r for r in records),refused=sum("error" in r for r in records),native_words_exact=total_words,
        unedited_words_exact=unchanged,actually_changed_words=changed,max_abs_native_flat_vs_independent_optical_oracle=max_flat,
        original_and_prior_unchanged=True,request_group_order_deterministic=True,exact_standard_id_manifest_preserved=True)
    (out/"calls.json").write_text(json.dumps(records,indent=2));(out/"evidence.json").write_text(json.dumps(result,indent=2));return result
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

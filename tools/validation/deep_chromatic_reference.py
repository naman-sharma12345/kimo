#!/usr/bin/env python3
"""Official OpenEXR SDK fixture and analytic component-transmission oracle.
Usage: python deep_chromatic_reference.py FILE --generate
       python deep_chromatic_reference.py FILE --verify OUTPUT_DIR
       python deep_chromatic_reference.py FILE --mcp /path/kimo-mcp --out NEW_DIR
"""
import argparse
import math
import json
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr

# z,back,associated R,G,B, general A, AR,AG,AB
MAX=float(np.finfo(np.float32).max)
GRID=[
 [(2,2,1,1,1,1,1,1,1),(1,1,0,0,0,.5,.75,.25,0)],
 [(1,1,.5,-.25,2,.25,.875,.125,0)],
 [(3,3,2,1,.75,1,1,1,1),(1,5,1,2,-.5,.5,.75,.4375,0)],
 [(1,5,1.5,.5,3,.25,.75,0,1),(1,5,-.5,1,5,.5,.5,.75,1)],
 [(3,3,-MAX,0,0,0,0,0,0),(1,1,MAX,0,0,0,0,0,0),(2,2,1,0,0,0,0,0,0)],
 [],
]
NAMES=["Z","ZBack","R","G","B","A","AR","AG","AB"]
OPAQUE={"A","AR","AG","AB"}
EXPECTED={
 "R":[.25,.5,1+2/3,.875,1,0],
 "G":[.75,-.25,.75+2*4/7,(.5+math.log(4)/.75)*.75/math.log(4),0,0],
 "B":[1,2,.5,4,0,0],
 "A":[1,.25,1,.625,0,0],
 "AR":[1,.875,1,.875,0,0],
 "AG":[1,.125,1,.75,0,0],
 "AB":[1,0,1,1,0,0],
}


def make_part(layer=None):
    channels={}
    for idx,n in enumerate(NAMES):
        actual=layer+"."+n if layer and n not in ("Z","ZBack") else n
        values=np.empty((1,len(GRID)),dtype=object)
        for x,pixel in enumerate(GRID):
            values[0,x]=np.array([s[idx] for s in pixel],dtype=np.float16 if n in ("G","AG") else np.float32) if pixel else None
        channels[actual]=exr.Channel(actual,values,1,1,n in OPAQUE)
    ids=np.empty((1,len(GRID)),dtype=object)
    for x,pixel in enumerate(GRID):
        ids[0,x]=np.arange(1,len(pixel)+1,dtype=np.uint32) if pixel else None
    channels["object.ID"]=exr.Channel("object.ID",ids,1,1,True)
    return exr.Part({"type":exr.deepscanline,"compression":exr.ZIPS_COMPRESSION,
                    "colorInteropID":"lin_rec709_scene"},channels,"named layer" if layer else "base layer")


def generate(path):
    exr.File([make_part(),make_part("studio.beauty")]).write(str(path))


def verify(path):
    with exr.File(str(path),separate_channels=True) as f:
        assert not f.header().get("type")==exr.deepscanline
        assert f.header()["colorInteropID"]=="lin_rec709_scene"
        assert f.header()["kimoDeepChromatic"]=="component_associated_scene_linear_v1"
        assert f.header()["kimoAlphaMode"]=="component_associated"
        assert set(f.channels())==set(EXPECTED)
        maximum=0.
        for n,truth in EXPECTED.items():
            c=f.channels()[n]; assert c.type()==exr.FLOAT and c.pLinear==(n in OPAQUE)
            expected=np.asarray(truth,np.float32)
            result=c.pixels[0]
            np.testing.assert_allclose(result,expected,rtol=2e-7,atol=2e-7)
            maximum=max(maximum,float(np.max(np.abs(result-expected))))
        return maximum


def sdk_bad_sources(source,out):
    with exr.File(str(source),separate_channels=True) as f:
        p=f.parts[0]
        for fault in ("missing_component","uint_component","bad_alpha","nan_emission",
                      "reversed_depth","nonlinear_color","scalar_alpha_tag"):
            h=dict(p.header);h.pop("name",None);h.pop("chunkCount",None)
            channels={n:exr.Channel(n,c.pixels.copy(),1,1,c.pLinear) for n,c in p.channels.items()}
            if fault=="missing_component":channels.pop("AB")
            elif fault=="uint_component":
                ch=channels["AR"];values=np.empty_like(ch.pixels)
                for x,a in enumerate(ch.pixels[0]):values[0,x]=np.ones(len(a),np.uint32) if a is not None else None
                channels["AR"]=exr.Channel("AR",values,1,1,True)
            elif fault in ("bad_alpha","nan_emission","reversed_depth"):
                n,v={"bad_alpha":("AG",1.5),"nan_emission":("B",np.nan),"reversed_depth":("ZBack",-1.)}[fault]
                old=channels[n].pixels[0,0]
                changed=old.copy();changed[0]=v
                channels[n].pixels[0,0]=changed
            elif fault=="nonlinear_color":h["colorInteropID"]="srgb_rec709_disp"
            else:h["kimoAlphaMode"]="straight"
            path=out/(fault+".exr");exr.File(h,channels).write(str(path))
            yield path


def run(call,source,out):
    out.mkdir(parents=True,exist_ok=False)
    raw=source.read_bytes();calls=[]
    def op(tool,q,ok=True):
        try:r=call(tool,**q)
        except RuntimeError as e:
            assert not ok,e;calls.append(dict(tool=tool,args=q,error=str(e)));return None
        assert ok,(tool,q,r);calls.append(dict(tool=tool,args=q,result=r));return r
    paths=[out/"base_flat.exr",out/"named_flat.exr"]
    for i,p in enumerate(paths):
        q=dict(source_path=str(source),source_part_index=i,path=str(p),association="component_associated_scene_linear")
        if i:q["layer"]="studio.beauty"
        r=op("flatten_deep_chromatic",q)
        assert r["standard_scalar_rgba_over_compatible"] is False and r["source_samples"]==10
    maximum=max(map(verify,paths))
    prior=out/"previous.exr";prior_bytes=b"previous intact master";prior.write_bytes(prior_bytes)
    base=dict(source_path=str(source),source_part_index=0,path=str(prior),association="component_associated_scene_linear")
    for q in (dict(base,association="scalar"),dict(base,layer="studio.beauty"),
              dict(base,source_part_index=1),dict(base,source_part_index=None)):
        op("flatten_deep_chromatic",q,False);assert prior.read_bytes()==prior_bytes
    for bad in sdk_bad_sources(source,out):
        op("flatten_deep_chromatic",dict(base,source_path=str(bad),source_part_index=0),False)
        assert prior.read_bytes()==prior_bytes
    route=dict(r="R",g="G",b="B",a="A")
    op("flatten_deep_exr",dict(source_path=str(source),source_part_index=0,path=str(prior),source_channels=route),False)
    op("remap_deep_density",dict(source_path=str(source),source_part_index=0,path=str(prior),
                                opacity_channel="A",color_passes=[dict(r="R",g="G",b="B")],density_scale=.5),False)
    op("extract_exr_channels",dict(source_path=str(paths[0]),path=str(prior),part_index=0,
                                  channels=route,domain="color",alpha_mode="straight"),False)
    assert prior.read_bytes()==prior_bytes
    data=out/"component_alpha_data.exr"
    op("extract_exr_channels",dict(source_path=str(paths[0]),path=str(data),part_index=0,
                                  channels=dict(r="AR",g="AG",b="AB",a="A"),domain="data",alpha_mode="straight"))
    with exr.File(str(data),separate_channels=True) as f:
        for n,source_n in zip("RGBA",["AR","AG","AB","A"]):
            np.testing.assert_allclose(f.channels()[n].pixels[0],np.asarray(EXPECTED[source_n],np.float32),rtol=2e-7,atol=2e-7)
    assert source.read_bytes()==raw
    evidence=dict(sdk=exr.__version__,outputs=2,analytic_channel_pixels=len(GRID)*7*2,
                  max_abs_f32_relative_to_rounded_oracle=maximum,successes=sum("result" in x for x in calls),
                  expected_refusals=sum("error" in x for x in calls))
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));(out/"calls.json").write_text(json.dumps(calls,indent=2))
    return evidence


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("source",type=Path)
    p.add_argument("--generate",action="store_true");p.add_argument("--verify",type=Path)
    p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path)
    a=p.parse_args()
    if a.generate:generate(a.source)
    if a.verify:print(max(verify(a.verify/"base_flat.exr"),verify(a.verify/"named_flat.exr")))
    if a.mcp:
        sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
        from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:
            print(json.dumps(run(k.call,a.source.resolve(),a.out.resolve()),indent=2))

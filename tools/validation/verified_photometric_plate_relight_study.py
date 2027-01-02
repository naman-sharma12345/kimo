#!/usr/bin/env python3
"""Larger native controlled photometric study on real CC0 mountain texture.

Known authored relief normals, neutral measured captures and separate
heldout; novel warm/cool directional response, no captured geometry claim.
"""
import argparse
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import verified_photometric_plate_relight_stock_proof as proof

W,H,FIRST=800,450,1401
ART_LIGHTS=[dict(direction=[-.6,.48,.64],irradiance=[2.45,1.28,.52]),
            dict(direction=[.6,-.2,.7745966692414834],irradiance=[.22,.65,1.45]),
            dict(direction=[0.,0.,-1.],irradiance=[40.,40.,40.])]


def fixture(stock):
    proof.W,proof.H,proof.N,proof.FIRST=W,H,1,FIRST
    proof.plate.W=W;proof.plate.H=H;proof.NEW=ART_LIGHTS
    y,x=np.mgrid[:H,:W];s=proof.plate.stock_frame(stock,"mthood.webm",1.45).astype(float)
    a=(.085+.78*s).astype(np.float32).astype(np.float64)
    p=proof.opaque(.025*s+np.array([.006,.009,.017]))
    # Controlled smooth diffuse relief field, not a normal inferred from
    # the photographed mountain. Two broad directional slopes establish
    # measured light responses independent of the actual stock texture.
    u=.55*np.sin(2*np.pi*x/W-.6)+.15*np.cos(4*np.pi*y/H)
    v=.39*np.cos(2*np.pi*y/H+.45)+.10*np.sin(3*np.pi*x/W)
    n=proof.normalized(np.stack((u,v,np.ones_like(u)),axis=-1))
    frames={}
    frames["ambient"]=p[None]
    for j,(d,e) in enumerate(zip(proof.DIRS,proof.ENERGY)):
        frames[f"training_{j}_capture"]=proof.capture(p,a,n,d,e)[None]
        vis=np.ones((H,W),np.float32)
        if j==5:
            cos=np.einsum("...j,j->...",n,d)
            vis[(cos>0.)&(cos<.08)]=0.
        frames[f"training_{j}_visibility"]=proof.mask(vis)[None]
    frames["heldout_capture"]=proof.capture(p,a,n,proof.HELD,proof.HELD_E)[None]
    frames["heldout_visibility"]=proof.mask(np.ones((H,W),np.float32))[None]
    base=frames["training_0_capture"].copy()
    base[0,0,0]=[-0.,3.,-3.,1.]
    active=np.ones((H,W),bool);active[:3,:]=False;active[-3:,:]=False;active[:,:3]=False;active[:,-3:]=False
    frames["base"]=base;frames["repair_region"]=proof.mask(active)[None]
    ref=proof.relight(p,a,n,ART_LIGHTS);ref[~active]=base[0][~active]
    return frames,a,n,ref,active


def run(binary,stock,out):
    out.mkdir();frames,a,n,ref,active=fixture(stock);roles=proof.author_roles(out,frames)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(binary),timeout=360) as k:
        prior=k.call("get_project");r=k.call(proof.TOOL,**proof.request(roles,out/"native"))
        assert r["published"] and k.call("get_project")==prior
    actual=proof.read_outputs(out/"native")[0]
    err=float(np.abs(actual.astype(float)-ref).max());exact=int((actual.view("u4")==ref.view("u4")).sum())
    assert err<4e-6 and np.array_equal(actual[~active].view("u4"),frames["base"][0][~active].view("u4"))
    sheet=Image.new("RGB",(1640,535),"#101923");d=ImageDraw.Draw(sheet)
    title=ImageFont.load_default(size=26);body=ImageFont.load_default(size=19)
    d.text((16,10),"KIMO / Measured diffuse mountain-plate relighting",font=title,fill="#e8f4fa")
    d.text((16,42),"Real CC0 stock as controlled diffuse texture; independently authored light-stage responses and heldout, not acquired geometry.",font=body,fill="#abc9d8")
    d.text((16,66),"Reviewed neutral training capture",font=body,fill="#e7f1f8")
    d.text((824,66),"Native new warm/cool directional lighting",font=body,fill="#e7f1f8")
    sheet.paste(proof.display(frames["training_0_capture"][0]),(16,85))
    sheet.paste(proof.display(actual),(824,85))
    sheet.save(out/"comparison.png");proof.display(actual).save(out/"native-relit-mountain.png")
    stats=dict(words=int(ref.size),exact_words=exact,max_rgba_error=err,protected_pixels=int((~active).sum()),peak_relit=float(actual[active,:3].max()))
    record=dict(binary_sha256=proof.sha(binary),stats=stats,native_result=r,stock_provenance=proof.PROVENANCE,
                comparison_sha256=proof.sha(out/"comparison.png"),actual_png_sha256=proof.sha(out/"native-relit-mountain.png"))
    (out/"proof.json").write_text(json.dumps(record,indent=2)+"\n")
    print(json.dumps({k:v for k,v in record.items() if k!="native_result"},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

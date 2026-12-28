#!/usr/bin/env python3
"""Actual high-resolution native refractive loupe on CC0 coastal stock.

Controlled authored calibration, not photographed glass or physically inferred
geometry; exact signed scene-linear native output and direct-target oracle.
"""
import argparse
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as proof

W,H,FIRST=960,540,1001


def smooth(x):
    x=np.clip(x,0,1)
    return x*x*(3-2*x)


def make(stock):
    proof.W,proof.H,proof.FIRST,proof.N=W,H,FIRST,1
    ys,xs=np.mgrid[:H,:W];xy=np.stack((xs,ys),axis=-1).astype(float)
    target=proof.opaque(proof.stock_frame(stock,"speedboat.webm",1.4))
    other=proof.stock_frame(stock,"mthood.webm",2.2)
    stripe_x=(xs%2).astype(float);stripe_y=(ys%2).astype(float)
    held=proof.opaque(np.stack((-.45-.20*other[:,:,0]-.30*stripe_x-.35*stripe_y,
                                1.25+.20*other[:,:,1]+.40*stripe_x+.40*stripe_y,
                                .15+.20*other[:,:,2]-.35*stripe_x+.35*stripe_y),axis=-1))
    # Authored spherical-looking front optic: a smooth nonlocal point-remap,
    # tinted channel throughput and separately authored foreground glints.
    center=np.array([W*.52,H*.47]);radius=H*.39
    d=(xy-center)/radius;r=np.linalg.norm(d,axis=-1)
    inner=1-smooth((r-.86)/.11)
    mask=1-smooth((r-1.0)/.014)
    radial=1-.58*inner*np.maximum(0.,1-r*r)
    q=np.rint((center+d*(radial*radius)[...,None])*8)/8
    q[r>=1.]=xy[r>=1.]
    assert np.all(q[:,:,0]>=0.) and np.all(q[:,:,0]<=W-1) and np.all(q[:,:,1]>=0.) and np.all(q[:,:,1]<=H-1)
    # Dark, narrow metallic rim plus optically-styled specular highlight.
    rim=smooth((r-.944)/.027)*(1-smooth((r-.995)/.019))
    edge=np.exp(-((r-.928)/.025)**2)
    angle=np.arctan2(d[:,:,1],d[:,:,0])
    key=np.exp(-((np.arctan2(np.sin(angle+2.2),np.cos(angle+2.2)))/.40)**2)
    kick=np.exp(-((np.arctan2(np.sin(angle-.74),np.cos(angle-.74)))/.28)**2)
    transmission=(1-mask[...,None]+mask[...,None]*np.array([.82,.94,.985]))*(1-.84*rim[...,None])
    t=np.rint(transmission*256)/256
    p=np.zeros_like(t)
    p+=mask[...,None]*np.array([.012,.018,.023])
    p+=rim[...,None]*(np.array([.025,.042,.072])+key[...,None]*np.array([.23,.39,.56])+kick[...,None]*np.array([.60,.40,.19]))
    p+=(edge*key)[...,None]*np.array([2.3,3.,3.6])
    p+=(edge*kick)[...,None]*np.array([.50,.89,1.21])
    # Dyadic calibration coefficients; exact sample-centered values remain
    # resolvable at this larger raster despite luminous authored highlights.
    p=np.rint(p*4096)/4096
    outside=r>=1.014
    p[outside]=0.;t[outside]=1.;q[outside]=xy[outside]
    patterns=[proof.opaque(np.repeat(v[:,:,None],3,axis=2)) for v in (np.zeros((H,W)),np.ones((H,W)),xs/1024.,ys/1024.)]
    frames={}
    for name,back in zip(proof.PATTERNS,patterns):
        frames[name+"_backing"]=[back]
        frames[name+"_capture"]=[proof.transport(back,p,t,q)]
    frames["heldout_backing"]=[held];frames["heldout_capture"]=[proof.transport(held,p,t,q)]
    frames["target_backing"]=[target]
    ref=proof.transport(target,p,t,q);ref[outside]=target[outside]
    return frames,ref,outside


def run(binary,stock,out):
    out.mkdir();frames,ref,outside=make(stock)
    inputs=proof.write_inputs(out,frames)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(binary),timeout=360) as k:
        before=k.call("get_project")
        result=k.call(proof.TOOL,inputs=inputs,dest_dir=str(out/"native"),**proof.GATES)
        assert result["published"] and before==k.call("get_project")
    actual=proof.read_output(out/"native")[0]
    err=float(np.max(np.abs(actual.astype(float)-ref)))
    exact=int((actual.view("u4")==ref.view("u4")).sum())
    assert err<2e-6 and np.array_equal(actual[outside].view("u4"),ref[outside].view("u4"))
    proof.display(actual).save(out/"native-glass-loupe.png")
    proof.display(frames["target_backing"][0]).save(out/"original-stock.png")
    sheet=Image.new("RGB",(1960,630),"#101923");d=ImageDraw.Draw(sheet)
    title=ImageFont.load_default(size=25);body=ImageFont.load_default(size=18)
    d.text((16,8),"KIMO / Calibrated front-optic study",fill="#ebf5fa",font=title)
    d.text((16,39),"Original CC0 coastal footage, measured point-remap under authored calibration, colored transmission and additive HDR glints.",fill="#acc6d7",font=body)
    d.text((16,64),"Original stock",fill="white",font=body);d.text((984,64),"Native 960 × 540 composite",fill="white",font=body)
    sheet.paste(proof.display(frames["target_backing"][0]),(16,86));sheet.paste(proof.display(actual),(984,86))
    sheet.save(out/"comparison.png")
    metrics={"binary_sha256":proof.sha(binary),"native_words":int(ref.size),"exact_words":exact,"max_rgba_error":err,
             "exact_outside_pixels":int(outside.sum()),"native_receipt":result,
             "stock_provenance":proof.PROVENANCE,"comparison_sha256":proof.sha(out/"comparison.png"),
             "actual_png_sha256":proof.sha(out/"native-glass-loupe.png")}
    (out/"proof.json").write_text(json.dumps(metrics,indent=2)+"\n")
    print(json.dumps({k:v for k,v in metrics.items() if k!="native_receipt"},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

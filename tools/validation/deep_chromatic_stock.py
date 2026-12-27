#!/usr/bin/env python3
"""Real CC0 plate with authored chromatic deep glass layers.

The stock is flat; depth, filter geometry and associated emission are
procedural authored inputs, not captured geometry or physical refraction.
Usage: python deep_chromatic_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_OUT
"""
import argparse
import hashlib
import json
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr
from deep_paired_stock import source_rgb,STOCK_SHA,W,H


def filters():
    yy,xx=np.mgrid[:H,:W]+.5
    result=[]
    for z,cx,cy,radius,base,facet in [
        (1.,135.,82.,65.,np.array([1.7,.54,.12]),np.array([.04,.16,.22])),
        (3.,207.,83.,58.,np.array([.10,1.08,1.72]),np.array([.28,.14,.02])),
    ]:
        dx=(xx-cx)/radius;dy=(yy-cy)/radius
        rho=np.hypot(dx,dy)
        theta=np.arctan2(dy,dx)
        cover=np.clip((1-rho)*radius+.5,0,1)
        thickness=np.sqrt(np.maximum(1-rho*rho,0.))*cover
        # Angular facets vary material thickness but not source geometry.
        facets=.78+.22*np.cos(6*theta)
        tau=thickness[...,None]*facets[...,None]*base
        alphas=-np.expm1(-tau)
        ring=np.exp(-np.square((rho-1)*radius/1.5))
        ring*=.5+.5*np.maximum(0,-.7*dx-.3*dy)
        # Color is associated to its own alpha. Additional narrow bright rim
        # emission remains legal even when a component is fully transmitting.
        color=alphas*facet+ring[...,None]*np.array([.30,.38,.43])
        scalar=cover*(.26+.15*thickness)
        a=np.concatenate([scalar[...,None],alphas],axis=2).astype(np.float32)
        result.append((z,z+1.,color.astype(np.float32),a,(rho<=1.05)))
    return result


def author(src,path,background):
    panes=filters()
    channels={n:np.empty((H,W),dtype=object) for n in ("Z","ZBack","A","AR","AG","AB","R","G","B")}
    rgb=np.zeros((H,W,3),np.float64)
    scalar=np.zeros((H,W,3),np.float64)
    alpha=np.zeros((H,W,4),np.float64)
    t=np.ones((H,W,4),np.float64);ts=np.ones((H,W),np.float64)
    for _,_,c,a,mask in panes:
        v=np.where(mask[...,None],c,0).astype(np.float64)
        opacity=np.where(mask[...,None],a,0).astype(np.float64)
        rgb+=t[...,1:]*v
        scalar+=ts[...,None]*v
        t*=1.-opacity
        ts*=1.-opacity[...,0]
    if background:
        rgb+=t[...,1:]*src
        scalar+=ts[...,None]*src
        t.fill(0)
    alpha=1.-t
    count=0
    for y in range(H):
        for x in range(W):
            s=[]
            # Authored storage order intentionally reversed from depth order.
            if background:s.append((6.,6.,src[y,x],np.ones(4,np.float32)))
            for z,back,c,a,mask in reversed(panes):
                if mask[y,x]:s.append((z,back,c[y,x],a[y,x]))
            count+=len(s)
            for n,k in [("Z",0),("ZBack",1)]:
                channels[n][y,x]=np.array([p[k] for p in s],np.float32) if s else None
            for i,n in enumerate("RGB"):
                channels[n][y,x]=np.array([p[2][i] for p in s],np.float32) if s else None
            for i,n in enumerate(("A","AR","AG","AB")):
                channels[n][y,x]=np.array([p[3][i] for p in s],np.float32) if s else None
    names={n:exr.Channel(n,a,1,1,n.startswith("A")) for n,a in channels.items()}
    exr.File({"type":exr.deepscanline,"compression":exr.ZIPS_COMPRESSION,
              "colorInteropID":"lin_rec709_scene"},names).write(str(path))
    return rgb.astype(np.float32),alpha.astype(np.float32),scalar.astype(np.float32),count


def read(path):
    with exr.File(str(path),separate_channels=True) as f:
        assert f.header()["kimoDeepChromatic"]=="component_associated_scene_linear_v1"
        rgb=np.stack([f.channels()[n].pixels for n in "RGB"],axis=2)
        alpha=np.stack([f.channels()[n].pixels for n in ("A","AR","AG","AB")],axis=2)
    return rgb,alpha


def panel(out,src,chromatic,scalar,trans,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def display(a,linear=True):
        a=np.clip(a,0,1)
        if linear:a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(255*a)))
    im=Image.new("RGB",(1374,570),"#101721");d=ImageDraw.Draw(im)
    def label(x,y,v,n=18,color="#e8eee9"):
        d.text((x,y),v,fill=color,font=ImageFont.load_default(size=n))
    label(24,14,"KIMO  /  DEEP OPTICAL TRANSMISSION",16,"#9cd7de")
    label(24,42,"Colored glass needs more than one opacity.",34)
    for i,(n,image,caption) in enumerate([
        ("01   SOURCE STOCK",src,"Actual CC0 camera plate"),
        ("02   COMPONENT ALPHA / NATIVE",chromatic,"Real Kimo seven-channel optical sweep"),
        ("03   SCALAR ALPHA / APPROXIMATION",scalar,"Independent wrong single-opacity comparator"),
    ]):
        x=24+i*448;label(x,103,n,17,"#f7d09a")
        im.paste(display(image).resize((432,243)),(x,134))
        label(x,388,caption,16)
    im.paste(display(trans,linear=False).resize((192,108)),(24,437))
    label(234,437,"Transmission RGB",23,"#9cd7de")
    label(234,469,"Each color has its own opacity; original scene-linear basis retained.",17)
    label(234,497,f"{metrics['scene_samples']:,} deep samples.  {metrics['different_from_scalar_pixels']:,} pixels differ from scalar approximation.",17)
    label(234,524,"Source: bellergy / CC0. Depth and glass absorption/emission are authored.",16,"#aabac5")
    im.save(out/"chromatic-stock-proof.png")


def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    src=source_rgb(stock)
    results={}
    for n,bg in [("scene",True),("glass",False)]:
        path=out/(n+"_deep.exr")
        exp_rgb,exp_alpha,scalar,count=author(src,path,bg)
        sha=hashlib.sha256(path.read_bytes()).hexdigest()
        flat=out/(n+"_flat.exr")
        r=call("flatten_deep_chromatic",source_path=str(path),path=str(flat),
               association="component_associated_scene_linear")
        assert r["source_samples"]==count and r["standard_scalar_rgba_over_compatible"] is False
        rgb,alpha=read(flat)
        np.testing.assert_allclose(rgb,exp_rgb,rtol=2e-7,atol=2e-7)
        np.testing.assert_allclose(alpha,exp_alpha,rtol=2e-7,atol=2e-7)
        assert hashlib.sha256(path.read_bytes()).hexdigest()==sha
        results[n]=(rgb,alpha,scalar,count,float(np.max(np.abs(rgb-exp_rgb))),
                    float(np.max(np.abs(alpha-exp_alpha))))
    scene=results["scene"];glass=results["glass"]
    changed=int(np.any(np.abs(scene[0]-scene[2])>1e-5,axis=2).sum())
    differing_alpha=int(np.any(np.abs(glass[1][:,:,1:]-glass[1][:,:,:1])>1e-5,axis=2).sum())
    assert changed>1000 and differing_alpha>1000
    metrics=dict(stock_sha256=STOCK_SHA,scene_samples=scene[3],glass_samples=glass[3],
                 verified_channel_pixels=2*W*H*7,max_rgb_error=max(scene[4],glass[4]),
                 max_component_or_general_alpha_error=max(scene[5],glass[5]),
                 different_from_scalar_pixels=changed,pixels_with_component_alpha_different_from_A=differing_alpha,
                 source="CC0 bellergy footage, authored optical depth/filter color/emission; no inferred scene geometry")
    panel(out,src,scene[0],scene[2],1.-glass[1][:,:,1:],metrics)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2))
    return metrics


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("kimo_mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path)
    a=p.parse_args();sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(a.kimo_mcp.resolve()),timeout=120) as k:
        print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

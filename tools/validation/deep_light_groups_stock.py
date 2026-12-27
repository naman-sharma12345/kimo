#!/usr/bin/env python3
"""Real CC0 stock camera plate + authored overlapping fog/emission light groups.
Verify exact original deep words and independent homogeneous optics before/after
native reweighting; no inferred camera geometry, lighting solve or comparison.
Usage: deep_light_groups_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_OUT
"""
import argparse
import gc
import json
from pathlib import Path
import sys
import numpy as np
import OpenEXR as exr
from deep_paired_stock import W,H,STOCK_SHA,source_rgb
from deep_light_groups_reference import ROOT,IDS,header,channel_arrays,emit,request,read,word,flatten,attrs,sha,fields

GAINS=[dict(channels={c:f"key.{c.upper()}" for c in "rgb"},gain=[.25,.75,2.]),
       dict(channels={c:f"fill.{c.upper()}" for c in "rgb"},gain=[1.5,1.,.5])]
KEY=np.array(GAINS[0]["gain"],np.float64);FILL=np.array(GAINS[1]["gain"],np.float64)

def authored(src):
    yy,xx=np.mgrid[:H,:W]+.5
    layers=[]
    # Two artist-authored optical volumes intersect. Warm key and cool fill
    # are separately stored original associated contributions; this is not
    # a camera depth estimate or a claim to relight captured stock geometry.
    for i,(cx,cy,rx,ry,z,b) in enumerate([(155.,79.,64.,47.,1.,4.),(192.,86.,63.,46.,2.,5.)]):
        u=(xx-cx)/rx;v=(yy-cy)/ry;r=np.hypot(u,v)
        mask=r<1.18
        rim=np.exp(-((r-.98)/.045)**2)*mask
        interior=np.exp(-2.4*r*r)*mask
        texture=(.75+.25*np.sin(8*u+2*np.sin(v*7)))*interior
        a=np.where(mask,np.clip(.50*rim+.30*interior,0,.8),0).astype(np.float16)
        key=(rim*.53+texture*.22)[...,None]*np.array([1.1,.45,.12])
        fill=(rim*.17+interior*.08)[...,None]*np.array([.12,.48,.95])
        if i==1:key*=.75;fill*=1.4
        residual=(.03*rim+.026*interior)[...,None]*np.array([.55,.72,1.])
        k,f=[np.where(mask[...,None],x,0).astype(np.float32) for x in (key,fill)]
        p=(k.astype(np.float64)+f.astype(np.float64)+residual).astype(np.float32)
        layers.append(dict(mask=mask,a=a,z=z,b=b,p=p,k=k,f=f,id=IDS[i]))
    intersection=layers[0]["mask"]&layers[1]["mask"]
    curve=82.+.10*(xx-171.)+5.*np.sin((xx-165.)*.07)
    strength=np.exp(-((yy-curve)/1.9)**2)*np.clip(1-((xx-173.)/65.)**2,0,1)
    mask=intersection&(strength>1e-6);strength=np.where(mask,strength,0)
    k=(strength[...,None]*np.array([1.05,.40,.055])).astype(np.float32)
    f=(strength[...,None]*np.array([.045,.22,.48])).astype(np.float32)
    p=(k.astype(np.float64)+f.astype(np.float64)).astype(np.float32)
    # Pure emissive point sheet inside both media. Same alpha0 before/after.
    layers.append(dict(mask=mask,a=np.zeros((H,W),np.float16),z=3.,b=3.,p=p,k=k,f=f,id=IDS[1]))
    zero=np.zeros_like(src)
    layers.append(dict(mask=np.ones((H,W),bool),a=np.ones((H,W),np.float16),z=6.,b=6.,p=src,k=zero,f=zero,id=IDS[2]))
    return layers

def write_source(path,layers):
    # Intentionally background first and overlapping volumes unsorted.
    grid=[]
    for y in range(H):
        for x in range(W):
            samples=[]
            for i in (3,1,2,0):
                l=layers[i]
                if l["mask"][y,x]:samples.append((l["z"],l["b"],l["a"][y,x],l["p"][y,x],l["k"][y,x],l["f"][y,x],l["id"],0x7e13 if i!=3 else 0x8000))
            grid.append(samples)
    ch=channel_arrays(grid,W,H)
    emit(path,header(W,H,(0,0),compression=exr.ZIPS_COMPRESSION),ch)
    total=sum(map(len,grid));del ch,grid;gc.collect();return total

def reweighted(p,k,f):
    # Gains are exact dyadics. No extreme cancellation in this shot; model
    # expected beauty from independent arithmetic on authored FLOAT values.
    delta=(KEY-1)*k.astype(np.float64)+(FILL-1)*f.astype(np.float64)
    return np.where(delta!=0,(p.astype(np.float64)+delta).astype(np.float32),p)

def integrate(layers,after):
    volumes=[]
    for l in layers[:2]:
        a=l["a"].astype(np.float64);tau=-np.log1p(-a);scale=np.ones_like(a);np.divide(tau,a,out=scale,where=a!=0)
        p=reweighted(l["p"],l["k"],l["f"]) if after else l["p"]
        volumes.append((tau,p.astype(np.float64)*scale[...,None],l["z"],l["b"]))
    t=np.ones((H,W),np.float64);rgb=np.zeros((H,W,3),np.float64)
    def segment(z,b):
        nonlocal t,rgb
        tau=np.zeros((H,W),np.float64);emission=np.zeros((H,W,3),np.float64)
        for ta,c,start,end in volumes:
            fraction=max(0.,min(end,b)-max(start,z))/(end-start);tau+=ta*fraction;emission+=c*fraction
        alpha=-np.expm1(-tau);weight=np.ones_like(tau);np.divide(alpha,tau,out=weight,where=tau!=0.)
        rgb+=t[...,None]*emission*weight[...,None];t*=np.exp(-tau)
    segment(1.,2.);segment(2.,3.)
    point=layers[2];p=reweighted(point["p"],point["k"],point["f"]) if after else point["p"]
    rgb+=t[...,None]*p.astype(np.float64)
    segment(3.,4.);segment(4.,5.)
    rgb+=t[...,None]*layers[3]["p"].astype(np.float64)
    return np.dstack((rgb.astype(np.float32),np.ones((H,W),np.float32)))

def verify_words(source,output):
    # Both independently reopened through official SDK. No native re-read
    # used as oracle, and no entire expected deep Python object copy.
    hs,a=read(source);hd,b=read(output);assert set(a)==set(b);assert hd["kimoAlphaMode"]=="associated"
    assert fields(source)==fields(output)
    h0,h1=attrs(source),attrs(output)
    for n in (b"channels",b"idManifest",b"dataWindow",b"displayWindow",b"worldToCamera",b"worldToNDC",b"chromaticities",b"whiteLuminance"):
        assert h0[n]==h1[n],n
    assert all(a[n][1:]==b[n][1:] for n in a)
    unedited=set(a)-set("RGB")-{f"{g}.{c}" for g in ("key","fill") for c in "RGB"}
    all_words=untouched=changed=0
    for i in range(W*H):
        n=len(a["A"][0].flat[i]);assert len(b["A"][0].flat[i])==n
        for c,name in enumerate("RGB"):
            p=a[name][0].flat[i];k=a[f"key.{name}"][0].flat[i];f=a[f"fill.{name}"][0].flat[i]
            d=(KEY[c]-1)*k.astype(np.float64)+(FILL[c]-1)*f.astype(np.float64)
            expected=np.where(d!=0,(p.astype(np.float64)+d).astype(np.float32),p)
            for n0,v in [(name,expected),(f"key.{name}",(KEY[c]*k.astype(np.float64)).astype(np.float32)),(f"fill.{name}",(FILL[c]*f.astype(np.float64)).astype(np.float32))]:
                got=b[n0][0].flat[i];old=a[n0][0].flat[i];assert np.array_equal(word(got),word(v)),(i,n0)
                all_words+=len(got);changed+=int(np.count_nonzero(word(got)!=word(old)))
        for name in unedited:
            old=a[name][0].flat[i];got=b[name][0].flat[i];assert np.array_equal(word(old),word(got)),(i,name)
            all_words+=len(old);untouched+=len(old)
    return all_words,untouched,changed

def panel(path,src,before,after,diff,metric):
    from PIL import Image,ImageDraw,ImageFont
    def display(a):
        x=np.clip(a[:,:,:3],0,1);v=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(v*255)))
    canvas=Image.new("RGB",(1320,830),"#111922");draw=ImageDraw.Draw(canvas)
    def text(x,y,s,size=20,col="#e1eaf1"):draw.text((x,y),s,fill=col,font=ImageFont.load_default(size=size))
    text(20,15,"KIMO / REVIEWED DEEP LIGHT GROUPS",18,"#8ed0dc")
    text(20,46,"Change rendered contributions inside overlapping deep samples.",30)
    for (x,y),title,data in [((20,118),"Original flat CC0 camera plate",src),((670,118),"Original warm key / cool fill",before),((20,484),"Reweighted key / fill (actual native flatten)",after),((670,484),"Amplified change (raster view only)",np.clip(diff*3.,0,1))]:
        text(x,y-26,title,18,"#f5c674")
        canvas.paste(display(data).resize((630,320),Image.Resampling.LANCZOS),(x,y))
    text(20,810,f"{metric['native_words_exact']:,} native words checked; {metric['unchanged_outside_pixels']:,} outside pixels unchanged. Original depth / opacity / IDs retained.",15,"#9dd0d6")
    canvas.save(path)

def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False);src=source_rgb(stock);layers=authored(src)
    original=out/"original-deep.exr";count=write_source(original,layers);original_sha=sha(original)
    edited=out/"reweighted-deep.exr";q=request(original,edited,GAINS,compression="zips")
    receipt=call("reweight_deep_light_groups",**q);assert sha(edited)==receipt["sha256"] and count==receipt["source_samples"]==receipt["output_deep_samples"]
    exact,keep,changed=verify_words(original,edited);gc.collect()
    before=flatten(call,original,out/"original-flat.exr");after=flatten(call,edited,out/"reweighted-flat.exr")
    want_before,want_after=integrate(layers,False),integrate(layers,True)
    err0=float(np.max(np.abs(before.astype(np.float64)-want_before)));err1=float(np.max(np.abs(after.astype(np.float64)-want_after)))
    assert max(err0,err1)<=2e-6,(err0,err1)
    outside=~(layers[0]["mask"]|layers[1]["mask"]|layers[2]["mask"])
    assert np.array_equal(word(before[:,:,:3][outside]),word(src[outside])) and np.array_equal(word(after[:,:,:3][outside]),word(src[outside]))
    assert np.array_equal(word(before[:,:,3]),word(after[:,:,3]))
    diff=np.abs(after[:,:,:3]-before[:,:,:3]);changed_pixels=int(np.count_nonzero(np.any(word(before)!=word(after),axis=2)))
    assert changed_pixels>1000 and sha(original)==original_sha
    evidence=dict(sdk=exr.__version__,stock_sha256=STOCK_SHA,source_and_output_samples=count,native_words_exact=exact,
        untouched_native_words_exact=keep,actually_changed_native_words=changed,unchanged_outside_pixels=int(outside.sum()),changed_picture_pixels=changed_pixels,
        original_flat_max_abs_vs_independent_optics=err0,edited_flat_max_abs_vs_independent_optics=err1,all_alpha_words_exact=True,
        original_sha256_unchanged=True,source="CC0 bellergy camera plate; explicitly authored overlapping fog volumes and emitting sheet; no captured depth recovery or geometry relighting")
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));(out/"native-receipt.json").write_text(json.dumps(receipt,indent=2))
    panel(out/"deep-light-groups-stock.png",src,before,after,diff,evidence);return evidence
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path);a=p.parse_args();sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

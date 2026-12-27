#!/usr/bin/env python3
"""Real CC0 stock frame with overlapping separately authored colored deep
volumes and an emitting point inside both. Independent vectorized
Beer–Lambert integral, not the native event sweep or a vendor comparison.

Usage: chromatic_stack_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_OUT
"""
import argparse
import json
from pathlib import Path
import sys

import numpy as np

from chromatic_deep_merge import sha,ASSOCIATION
from chromatic_deep_merge_stock import pane_file
from chromatic_stack_reference import MODEL,POINTS
from deep_chromatic_stock import filters,read
from deep_paired_stock import source_rgb,STOCK_SHA,W,H

def prepare(stock,out):
    src=source_rgb(stock)
    yy,xx=np.mgrid[:H,:W]+.5
    optical=[]
    paths=[]
    # These nonzero optical intervals intersect across the real footage. The
    # input is flat stock; the pane geometry/absorption is authored.
    for i,(_,_,color,alpha,mask) in enumerate(filters()):
        z,b=1.+i,4.+i
        p=out/f"volume_{i}.exr"
        pane_file(p,color,alpha,mask,np.full((H,W),z,np.float32),np.full((H,W),b,np.float32))
        optical.append((mask,color,alpha,z,b));paths.append(p)
    # Shaped emissive point sheet lies INSIDE the intersection, at Z=3.
    mask=optical[0][0]&optical[1][0]
    center=82.+.12*(xx-171.)+5.*np.sin((xx-165.)*.07)
    emission=np.exp(-np.square((yy-center)/2.3))*np.clip(1.-np.square((xx-171.)/60.),0,1)
    emission=np.where(mask,emission,0)
    # The point has independent general/component opacities and warm
    # associated emission. This is not a physically reconstructed light ray.
    alpha=(emission[...,None]*np.array([.19,.10,.25,.36])).astype(np.float32)
    color=(emission[...,None]*np.array([.77,.33,.06])).astype(np.float32)
    valid=mask&(emission>1e-6)
    p=out/"interior_emission.exr";depth=np.full((H,W),3.,np.float32)
    pane_file(p,color,alpha,valid,depth,depth)
    optical.append((valid,color,alpha,3.,3.));paths.append(p)
    depth=np.full((H,W),6.,np.float32);ones=np.ones((H,W,4),np.float32);valid=np.ones((H,W),bool)
    p=out/"stock_background.exr";pane_file(p,src,ones,valid,depth,depth)
    paths.append(p)
    return src,optical,paths

def integrated_oracle(src,optical):
    # Brute vectorized analytic integration over predetermined original
    # physical endpoints: [1,2], [2,3], interior point, [3,4], [4,5].
    # For every active original homogeneous interval i, q_i = tau_i f_i,
    # tau_i=-log(1-a_i), and associated emissive source coefficient
    # C_i*tau_i/a_i*f_i. The per-segment integral is
    # sum(coefficients)*(1-exp(-sum(q_i)))/sum(q_i).
    volumes=[]
    for mask,c,a,z,b in optical[:2]:
        a=np.where(mask[...,None],a,0).astype(np.float64)
        c=np.where(mask[...,None],c,0).astype(np.float64)
        tau=-np.log1p(-a)
        scale=np.ones_like(a)
        np.divide(tau,a,out=scale,where=a!=0)
        volumes.append((tau,c*scale[...,1:],z,b))
    t=np.ones((H,W,4),np.float64);rgb=np.zeros((H,W,3),np.float64)
    def segment(z,b):
        nonlocal t,rgb
        total=np.zeros_like(t);emission=np.zeros_like(rgb)
        for tau,coeff,s,e in volumes:
            fraction=max(0.,min(e,b)-max(s,z))/(e-s)
            total+=tau*fraction;emission+=coeff*fraction
        alpha=-np.expm1(-total);weight=np.ones_like(total)
        np.divide(alpha,total,out=weight,where=total!=0.)
        rgb+=t[...,1:]*emission*weight[...,1:];t*=np.exp(-total)
    point=optical[2]
    segment(1.,2.);segment(2.,3.)
    mask,c,a,_,_=point
    rgb+=t[...,1:]*np.where(mask[...,None],c,0).astype(np.float64)
    t*=1.-np.where(mask[...,None],a,0).astype(np.float64)
    segment(3.,4.);segment(4.,5.)
    rgb+=t[...,1:]*src.astype(np.float64)
    return rgb.astype(np.float32)

def incorrect_flat_order(src,optical):
    t=np.ones((H,W,3),np.float64);rgb=np.zeros((H,W,3),np.float64)
    # Flatten each original whole source independently, then use one
    # foreground order: A, internal point sheet, B. This cannot know that
    # the interior point passes through only part of each original volume.
    for i in (0,2,1):
        mask,c,a,_,_=optical[i]
        rgb+=t*np.where(mask[...,None],c,0).astype(np.float64)
        t*=1.-np.where(mask[...,None],a[...,1:],0).astype(np.float64)
    rgb+=t*src.astype(np.float64)
    return rgb.astype(np.float32)

def panel(path,src,result,wrong,diff,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def disp(a):
        a=np.clip(a,0,1);a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(255*a))).resize((416,234))
    im=Image.new("RGB",(1344,550),"#101722");d=ImageDraw.Draw(im)
    def label(x,y,text,size=17,color="#e9f0f1"):
        d.text((x,y),text,font=ImageFont.load_default(size=size),fill=color)
    label(20,14,"KIMO / INDEPENDENT COMPONENT-OPACITY VOLUME SOLVE",16,"#9ed7dc")
    label(20,41,"Overlapping original deep volumes and an interior emissive sheet.",26)
    for i,(name,a,note) in enumerate([
        ("01   ORIGINAL CC0 CAMERA PLATE",src,"Actual stock, no captured depth"),
        ("02   NATIVE JOINT DEPTH SOLVE",result,"Two overlapping media + interior point"),
        ("03   WRONG WHOLE-PLATE FLAT OVER",wrong,"Independent fixed-order approximation"),
    ]):
        x=20+i*438;label(x,90,name,16,"#f7cb91");im.paste(disp(a),(x,117));label(x,363,note,16)
    # Difference display is explicitly a visualization, not the engine output.
    heat=np.zeros((H,W,3),np.float32);v=np.clip(diff*5.,0,1)
    heat[...,0]=v;heat[...,1]=v*.65
    im.paste(Image.fromarray(np.uint8(np.round(heat*255))).resize((184,104)),(20,410))
    label(220,408,f"{metrics['source_samples']:,} original deep samples. {metrics['analytical_flat_channel_pixels']:,} channel-pixels checked against independent oracle.",19,"#b1d5d2")
    label(220,441,f"Wrong flat ordering differs at {metrics['different_from_flat_order_pixels']:,} pixels. Inset: absolute RGB difference x5 (display only).",16)
    label(220,478,"CC0 bellergy footage. Optical depths, absorption and interior emission authored; no recovered scene geometry or refraction.",15,"#aab9c5")
    im.save(path)

def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    src,optical,paths=prepare(stock,out)
    expected=integrated_oracle(src,optical)
    wrong=incorrect_flat_order(src,optical)
    diff=np.max(np.abs(expected-wrong),axis=2)
    changed=int((diff>1e-5).sum());assert changed>500
    count=W*H+sum(int(mask.sum()) for mask,_,_,_,_ in optical)
    before=[sha(p) for p in paths]
    actual=[];exact=0;worst=0.;hashes=[]
    for label,sequence in [("a",paths),("b",[paths[3],paths[1],paths[2],paths[0]])]:
        flat=out/f"joint_{label}.exr"
        r=call("flatten_deep_chromatic_stack",plates=[dict(source_path=str(p),sha256=sha(p)) for p in sequence],path=str(flat),
            association=ASSOCIATION,overlap_model=MODEL,coincident_points=POINTS)
        assert r["source_samples"]==count and r["sha256"]==sha(flat)
        assert r["reviewed_snapshot_and_final_source_sha_verified"] and not r["intermediate_flat_or_tidy_rounding"]
        rgb,alpha=read(flat)
        np.testing.assert_allclose(rgb,expected,rtol=2e-7,atol=2e-7)
        assert np.array_equal(alpha,np.ones_like(alpha))
        exact+=int((rgb.view(np.uint32)==expected.view(np.uint32)).sum())+alpha.size
        worst=max(worst,float(np.max(np.abs(rgb-expected))))
        actual.append(rgb);hashes.append(sha(flat))
    assert np.array_equal(actual[0].view(np.uint32),actual[1].view(np.uint32)) and hashes[0]==hashes[1]
    assert [sha(p) for p in paths]==before
    metrics=dict(stock_sha256=STOCK_SHA,source_samples=count,
        analytical_flat_channel_pixels=2*W*H*7,bit_exact_channel_pixels=exact,max_abs_rgb_vs_oracle=worst,max_abs_alpha_vs_oracle=0.,
        different_from_flat_order_pixels=changed,identical_native_flat_files_across_reviewed_request_order=True,
        source_hashes_unchanged=True,source="CC0 bellergy footage, independently authored deep volumes and interior emission; not recovered geometry/refraction")
    panel(out/"chromatic-stack-stock.png",src,actual[0],wrong,diff,metrics)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("kimo_mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path);a=p.parse_args()
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.kimo_mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

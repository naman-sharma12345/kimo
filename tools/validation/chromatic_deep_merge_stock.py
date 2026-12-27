#!/usr/bin/env python3
"""Real CC0 camera plate + independently authored deep panes, with different
depth order on either side of their overlap. Verify exact original sample
words, request-order invariance, and independent chromatic flatten oracle.

Usage: python chromatic_deep_merge_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_DIR
"""
import argparse
import json
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr

from chromatic_deep_merge import sha,PROFILE,ASSOCIATION,COINCIDENT
from deep_chromatic_stock import filters,read
from deep_paired_stock import source_rgb,STOCK_SHA,W,H

NAMES=("A","AB","AG","AR","B","G","R","Z","ZBack")

def pane_file(path,color,alpha,mask,z,back):
    channels={n:np.empty((H,W),object) for n in NAMES}
    for y in range(H):
        for x in range(W):
            if not mask[y,x]:
                for n in NAMES:channels[n][y,x]=None
                continue
            values=dict(zip(("A","AR","AG","AB"),alpha[y,x]))
            values.update(zip("RGB",color[y,x]))
            values.update(Z=z[y,x],ZBack=back[y,x])
            for n in NAMES:channels[n][y,x]=np.array([values[n]],np.float32)
    exr.File(dict(type=exr.deepscanline,compression=exr.ZIPS_COMPRESSION,
        colorInteropID="lin_rec709_scene",kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated"),
        {n:exr.Channel(n,channels[n],1,1,n.startswith("A")) for n in NAMES}).write(str(path))

def independent_flat(src,panes,order):
    # Isolated full, non-overlapping depth intervals: each stored associated
    # value enters exactly once in the per-pixel selected depth order.
    result=np.zeros((H,W,3),np.float64)
    t=np.ones((H,W,4),np.float64)
    for rank in range(2):
        for j,(_,c,a,mask,_,_) in enumerate(panes):
            active=(order==j if rank==0 else order!=j)&mask
            v=np.where(active[...,None],c,0).astype(np.float64)
            opacity=np.where(active[...,None],a,0).astype(np.float64)
            result+=t[...,1:]*v;t*=1.-opacity
    result+=t[...,1:]*src.astype(np.float64)
    return result.astype(np.float32)

def verify_native(path,paths):
    # SDK reopens actual reviewed source and merged native words as typed
    # FLOAT arrays. Independent per-pixel depth sort on the stored samples.
    def load(p):
        with exr.File(str(p),separate_channels=True) as f:
            assert f.header()["kimoDeepChromatic"]==PROFILE
            assert set(f.channels())==set(NAMES)
            assert all(c.type()==exr.FLOAT for c in f.channels().values())
            return {n:c.pixels.copy() for n,c in f.channels().items()}
    source=[load(p) for p in paths];merged=load(path)
    words=0
    for i in range(W*H):
        ordered=sorted((s for s in source if s["Z"].flat[i] is not None),key=lambda s:float(s["Z"].flat[i][0]))
        for n in NAMES:
            expected=np.concatenate([s[n].flat[i] for s in ordered]).view(np.uint32)
            actual=merged[n].flat[i].view(np.uint32)
            if not np.array_equal(actual,expected):raise AssertionError((i,n,actual,expected))
            words+=len(expected)
    return words

def panel(path,src,actual,wrong,depth_order,changed,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def disp(a):
        a=np.clip(a,0,1);a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(255*a))).resize((416,234))
    im=Image.new("RGB",(1344,550),"#101722");d=ImageDraw.Draw(im)
    def label(x,y,text,size=17,color="#e9f0f1"):
        d.text((x,y),text,font=ImageFont.load_default(size=size),fill=color)
    label(20,14,"KIMO / VERIFIED DEEP OPTICAL HANDOFF",16,"#9ed7dc")
    label(20,41,"Merge original depth samples instead of guessing one flat layer order.",26)
    for i,(name,a,note) in enumerate([
        ("01   ORIGINAL CC0 STOCK",src,"Actual camera plate"),
        ("02   NATIVE REGISTERED DEEP MERGE",actual,"Depth order differs by pixel"),
        ("03   INCORRECT GLOBAL FRONT ORDER",wrong,"Independent fixed-order comparator"),
    ]):
        x=20+i*438;label(x,90,name,16,"#f7cb91")
        im.paste(disp(a),(x,117));label(x,363,note,16)
    # Visualize just the overlap where native depth order reverses.
    mask=np.zeros((H,W,3),np.uint8);mask[depth_order==0]=[80,174,222];mask[depth_order==1]=[238,156,68]
    mask[~changed]=[23,31,43]
    im.paste(Image.fromarray(mask).resize((184,104)),(20,410))
    label(220,408,f"{metrics['native_words_exact']:,} native depth/optical words exact; {metrics['analytical_flat_channel_pixels']:,} flat channel-pixels checked.",20,"#b1d5d2")
    label(220,442,f"Fixed whole-layer order differs at {metrics['pixels_different_from_global_order']:,} pixels. Both reviewed request orders yield identical native picture.",16)
    label(220,478,"CC0 bellergy camera plate. Glass depth, absorption and emission authored; no captured depth/refraction claim.",15,"#aab9c5")
    im.save(path)

def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    src=source_rgb(stock)
    yy,xx=np.mgrid[:H,:W]+.5
    # The panes are independently authored. Their opposite order on either
    # side of this explicit depth boundary makes global flat plate ordering
    # an invalid substitute. Nonzero intervals never intersect.
    first=(xx<173.)
    panes=[]
    paths=[]
    for j,(_,_,c,a,mask) in enumerate(filters()):
        front=first if j==0 else ~first
        z=np.where(front,1.,3.).astype(np.float32); b=z+1
        p=out/f"pane_{j}.exr";pane_file(p,c,a,mask,z,b);paths.append(p)
        panes.append((p,c,a,mask,z,b))
    background=out/"stock_background.exr"
    depth=np.full((H,W),6.,np.float32);ones=np.ones((H,W,4),np.float32);all_px=np.ones((H,W),bool)
    pane_file(background,src,ones,all_px,depth,depth);paths.append(background)
    before=[sha(p) for p in paths]
    order=np.where(first,0,1)
    expected=independent_flat(src,panes,order)
    wrong=independent_flat(src,panes,np.zeros_like(order))
    changed=np.any(np.abs(expected-wrong)>1e-5,axis=2)
    assert changed.sum()>500
    n=0;maxerr=0.;images=[];receipts=[]
    for label,sequence in [("a",paths[::-1]),("b",[paths[1],paths[2],paths[0]])]:
        merged=out/f"merged_{label}.exr";flat=out/f"flat_{label}.exr"
        r=call("merge_deep_chromatic",plates=[dict(source_path=str(p),sha256=sha(p)) for p in sequence],
            path=str(merged),association=ASSOCIATION,coincident_points=COINCIDENT,compression="zips")
        assert r["sha256"]==sha(merged) and r["reviewed_snapshot_and_final_source_sha_verified"]
        count=verify_native(merged,paths);n+=count
        assert count==r["output_deep_samples"]*9 and r["input_samples"]==r["output_deep_samples"]
        receipts.append(r)
        r2=call("flatten_deep_chromatic",source_path=str(merged),path=str(flat),association=ASSOCIATION)
        assert r2["source_samples"]==r["input_samples"]
        rgb,alpha=read(flat)
        np.testing.assert_allclose(rgb,expected,atol=2e-7,rtol=2e-7)
        assert np.array_equal(alpha,np.ones_like(alpha))
        maxerr=max(maxerr,float(np.max(np.abs(rgb-expected))))
        images.append(rgb)
    assert before==[sha(p) for p in paths]
    assert np.array_equal(images[0].view(np.uint32),images[1].view(np.uint32))
    assert receipts[0]["sha256"]==receipts[1]["sha256"] # physical ordering, no ties
    metrics=dict(stock_sha256=STOCK_SHA,source_samples=receipts[0]["input_samples"],
        native_words_exact=n,analytical_flat_channel_pixels=2*W*H*7,max_abs_rgb_vs_oracle=maxerr,
        max_abs_alpha_vs_oracle=0.,pixels_different_from_global_order=int(changed.sum()),
        identical_native_file_and_flat_picture_across_request_order=True,source_hashes_unchanged=True,
        source="CC0 bellergy footage; authored optical depths and glass absorption/emission, not captured geometry/refraction")
    panel(out/"chromatic-deep-merge-stock.png",src,images[0],wrong,order,changed,metrics)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2))
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("kimo_mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path);a=p.parse_args()
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.kimo_mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

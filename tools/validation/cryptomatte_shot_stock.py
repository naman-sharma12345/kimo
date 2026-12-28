#!/usr/bin/env python3
"""Actual CC0 stock frames and explicitly authored moving boat/wake ranked
coverage (not inferred segmentation) -> verified Cryptomatte shot turnover ->
actual native matte and cutout timeline render, save/reload. Every selected
coverage and output RGBA FLOAT32 word independently checked.
Usage: cryptomatte_shot_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_DIR
"""
import argparse
import json
from pathlib import Path
import sys
import numpy as np
import OpenEXR as exr
from chromatic_finish_stock import stocks
from deep_paired_stock import W,H,STOCK_SHA
from cryptomatte_shot_reference import ROOT,FIRST,RECORD,RATE,LAYER,NAMES,BITS,SELECT,fbits,write_beauty,write_ranks,write_pair_manifests,run_positive,read_rgba,sha

def artist_ranks(i):
    y,x=np.mgrid[:H,:W]+.5
    # Authored tracking-like shapes around visible craft and its trail. Not
    # an inferred segmentation, camera solve or true renderer contribution.
    # Quantized dyadic coverage means a true absolute mixed raster sum.
    cx,cy=106.+i*2.0,71.+i*.35
    hero=np.clip(1.25-np.hypot((x-cx)/9.0,(y-cy)/4.5),0.,1.)*.75
    u=(x-(cx-20.))*.98+(y-(cy+2.))*.19
    v=-(x-(cx-20.))*.19+(y-(cy+2.))*.98
    edge=np.clip(1.20-np.hypot(u/26.0,v/4.8),0.,1.)*.45
    wh=np.rint(hero*32.).astype(np.float32)/32.
    we=np.minimum(np.rint(edge*32.).astype(np.float32)/32.,1.-wh)
    wg=1.-wh-we
    weights=np.stack([wh,we,wg],axis=-1);order=np.argsort(-weights,axis=-1,kind="stable")
    ww=np.take_along_axis(weights,order,axis=-1);ids=np.asarray([BITS[n] for n in NAMES],np.uint32)[order]
    ids=np.where(ww>0,ids,0).astype(np.uint32);zero=np.zeros((H,W),np.float32);ranks={}
    for k,r in enumerate([(fbits(ids[:,:,0]),ww[:,:,0],fbits(ids[:,:,1]),ww[:,:,1]),(fbits(ids[:,:,2]),ww[:,:,2],zero,zero)]):
        for n,v in zip("RGBA",r):ranks[f"{LAYER}{k:02d}.{n}"]=v
    return ranks

def panel(path,frames,out,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def display(x):
        x=np.clip(x[:,:,:3],0,1);x=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(x*255)))
    # Each native frame is 320x180; keep exact aspect. For the tiny boat
    # selected region, include zoomed crops of actual native pixels too.
    im=Image.new("RGB",(1344,856),"#111922");d=ImageDraw.Draw(im)
    def text(x,y,s,size=18,col="#e1eaf1"):d.text((x,y),s,fill=col,font=ImageFont.load_default(size=size))
    text(20,12,"KIMO / VERIFIED EDITABLE CRYPTOMATTE SHOT",16,"#90d0d8")
    text(20,40,"Select reviewed object and wake coverage across actual stock frames.",25)
    for i,src in enumerate(frames):
        x=16+i*332
        matte=read_rgba(out/"matte-reloaded"/f"frame_{RECORD+i:08}.exr")
        cut=read_rgba(out/"cutout-reloaded"/f"frame_{RECORD+i:08}.exr")
        for y,title,arr in [(104,f"Original CC0 plate / {i+1}",src),(316,"Native selected coverage",matte),(528,"Native associated cutout",cut)]:
            text(x,y-23,title,16,"#f2ca83");im.paste(display(arr),(x,y))
        crop=(55,51,133,89)
        im.paste(display(cut).crop(crop).resize((320,110),Image.Resampling.NEAREST),(x,722))
        text(x,708,"Cutout detail (display enlargement)",13,"#a0bac4")
    text(20,840,f"{metrics['native_timeline_RGBA_words_exact']:,} exact native RGBA words through save/reload. Authored absolute coverage, not auto-segmentation.",15,"#9cd3d9")
    im.save(path)

def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False);root=out/"paired-shot";root.mkdir()
    frames=stocks(stock)
    for i,src in enumerate(frames):
        rgba=np.dstack((src,np.ones((H,W),np.float32)));n=FIRST+i
        write_beauty(root/f"frame_{n:08}.exr",rgba,associated=True);write_ranks(root/f"crypto_{n:08}.exr",artist_ranks(i),i)
    write_pair_manifests(root,W,H,associated=True);original={p:sha(p) for p in root.iterdir()}
    total=0;receipts={}
    for mode in ("matte","cutout"):
        words,r,_,expect=run_positive(call,root,out,mode,W,H);total+=words;receipts[mode]=r
    counts=[int(np.count_nonzero(q[1])) for q in expect]
    assert all(100<v<2000 for v in counts) and all(sha(p)==v for p,v in original.items())
    evidence=dict(sdk=exr.__version__,source="CC0 bellergy stock, hand-authored boat/wake rank coverage; no auto-segmentation or captured depth",stock_sha256=STOCK_SHA,
        distinct_original_frames=len(frames),rational_shot_rate="24000/1001 (authored assignment, source was 25 fps)",selected_names=SELECT,selected_pixels_per_frame=counts,
        native_timeline_RGBA_words_exact=total,independent_rank_ID_words=True,original_pairs_unchanged=True,exact_save_reload_undo_redo=True)
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));(out/"native-receipts.json").write_text(json.dumps(receipts,indent=2));panel(out/"cryptomatte-shot-stock.png",frames,out,evidence);return evidence
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path);a=p.parse_args();sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

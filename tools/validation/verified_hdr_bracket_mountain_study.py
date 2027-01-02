#!/usr/bin/env python3
"""High-resolution controlled HDR exposure recovery on actual CC0 Mount Hood.

The scene-light derivative and multiple clipped capture exposures are
independently authored from licensed stock. The native result must match
the known scene, not a guessed highlight or a photographic RAW claim.
"""
import argparse
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import verified_hdr_bracket_stock_proof as proof

W,H,FIRST=960,540,1201


def fixture(stock):
    proof.W,proof.H,proof.N,proof.FIRST=W,H,1,FIRST
    proof.plate.W,proof.plate.H=W,H
    y,x=np.mgrid[:H,:W]
    # Actual mountain texture in a controlled HDR illumination region.
    # A sufficiently large protected collar remains at its known original
    # scene-light values; all genuinely censored detail is inside the edit.
    src=proof.plate.stock_frame(stock,"mthood.webm",1.6).astype(np.float64)
    rr=np.hypot((x-W*.52)/(W*.42),(y-H*.49)/(H*.37))
    bg=.74*src+.025
    ambient=1.+7.0*(1.-proof.smooth((rr-.57)/.30))
    scene=np.rint(bg*ambient[...,None]*4096)/4096
    scene[scene==0.]=0.
    t=proof.opaque(scene)[None]
    images={}
    for i,g in enumerate(proof.GAINS):
        images[f"training_{i}_capture"]=proof.capture(t,g)
        images[f"training_{i}_visibility"]=proof.mask(np.ones((1,H,W),np.float32))
    images["heldout_capture"]=proof.capture(t,proof.HELDOUT)
    images["heldout_visibility"]=proof.mask(np.ones((1,H,W),np.float32))
    base=proof.opaque(images["training_0_capture"][...,:3].astype(float)-proof.BLACK)
    base[0,0,0]=[-0.,3.5,-2.5,1.]
    images["base"]=base
    active=(x>=28)&(x<W-28)&(y>=28)&(y<H-28)
    images["repair_region"]=proof.mask(active[None])
    return images,t


def view(img):
    # Explicit identical -3 stop display exposure, keeping recovered HDR
    # detail visible without modifying or grading the native EXR itself.
    rgb=np.clip(img[...,:3].astype(float)/8.,0.,1.)
    rgb=np.where(rgb<.0031308,12.92*rgb,1.055*np.power(rgb,1/2.4)-.055)
    return Image.fromarray(np.round(255*rgb).astype(np.uint8),"RGB")


def panel(out,base,native,stats):
    sheet=Image.new("RGB",(1960,1020),"#0f1924");d=ImageDraw.Draw(sheet)
    title=ImageFont.load_default(size=29);body=ImageFont.load_default(size=20)
    d.text((16,12),"KIMO / Real-stock HDR exposure reconstruction study",font=title,fill="#edf6fa")
    d.text((16,48),"Actual CC0 mountain texture in a calibrated HDR derivative; same -3 stop display for both decoded native pictures.",font=body,fill="#b6cedd")
    for j,(label,a) in enumerate([("Nominal exposure (recorded clipped)",base),("Native bracket radiance (recorded shorter exposures)",native)]):
        x=16+j*968;d.text((x,76),label,font=body,fill="#eaf4f8")
        sheet.paste(view(a),(x,104))
    crop=(350,225,650,375)
    for j,(label,a) in enumerate([("Clipped detail at 2x",base),("Recovered actual detail at 2x",native)]):
        # Aspect-preserving 2x crop, with full images above.
        x=16+j*968;d.text((x,659),label,font=body,fill="#eaf4f8")
        sheet.paste(view(a).crop(crop).resize((600,300),Image.Resampling.NEAREST),(x+160,683))
    d.text((16,991),f"Recovered upper-censored RGB channels: {stats['upper_censored_channels']:,}; independent exact FLOAT words: {stats['exact_words']:,}/{stats['words']:,}.",font=body,fill="#b1e3d9")
    sheet.save(out/"comparison.png");view(native).save(out/"native-recovered-hdr-view.png")


def run(binary,stock,out):
    out.mkdir();images,truth=fixture(stock);inputs=proof.write_inputs(out,images)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(binary),timeout=360) as k:
        prior=k.call("get_project")
        r=k.call(proof.TOOL,**proof.request(inputs,out/"native"))
        assert r["published"] and k.call("get_project")==prior
    actual=proof.read_outputs(out/"native")[0];base=images["base"][0];active=images["repair_region"][0,...,0]==1.
    ref=truth[0].copy();ref[~active]=base[~active]
    err=float(np.abs(actual.astype(float)-ref).max())
    exact=int((actual.view("u4")==ref.view("u4")).sum())
    assert err<2e-6 and np.array_equal(actual[~active].view("u4"),base[~active].view("u4"))
    lo,hi,counts=proof.independent_counts(images,0)
    row=r["frame_metrics"][0]
    assert row["recovered_upper_censored_channels"]==hi and row["visible_training_counts"]==counts
    assert hi>1000 and np.max(actual[active,:3])>2.
    stats=dict(words=int(ref.size),exact_words=exact,max_rgba_error=err,protected_pixels=int((~active).sum()),upper_censored_channels=hi,
               lower_censored_channels=lo,peak_scene_radiance=float(np.max(actual[active,:3])))
    panel(out,base,actual,stats)
    record=dict(binary_sha256=proof.sha(binary),stats=stats,native_result=r,stock_provenance=proof.PROVENANCE,
                comparison_sha256=proof.sha(out/"comparison.png"),actual_png_sha256=proof.sha(out/"native-recovered-hdr-view.png"))
    (out/"proof.json").write_text(json.dumps(record,indent=2)+"\n")
    print(json.dumps({k:v for k,v in record.items() if k!="native_result"},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

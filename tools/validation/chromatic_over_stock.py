#!/usr/bin/env python3
"""Actual deep-to-flat component-alpha handoff on a real CC0 camera plate.
Depth and glass absorption/emission are authored, not captured geometry.
Usage: python chromatic_over_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_OUT
"""
import argparse
import hashlib
import json
from pathlib import Path
import sys

import numpy as np
import OpenEXR as exr
from deep_chromatic_stock import run as deep_run,read
from deep_paired_stock import source_rgb,STOCK_SHA,W,H


def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()


def background_plate(src,path):
    channels={n:exr.Channel(n,src[:,:,i].copy(),1,1,False) for i,n in enumerate("RGB")}
    for n in ("A","AR","AG","AB"):
        channels[n]=exr.Channel(n,np.ones((H,W),np.float32),1,1,True)
    exr.File({"type":exr.scanlineimage,"compression":exr.NO_COMPRESSION,
              "colorInteropID":"lin_rec709_scene","kimoAlphaMode":"component_associated",
              "kimoDeepChromatic":"component_associated_scene_linear_v1"},channels).write(str(path))


def render_panel(path,source,direct,composite,reverse,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def disp(a):
        a=np.clip(a,0,1);a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(255*a))).resize((416,234))
    im=Image.new("RGB",(1344,478),"#101722");d=ImageDraw.Draw(im)
    def label(x,y,text,size=17,color="#e9f0f1"):
        d.text((x,y),text,font=ImageFont.load_default(size=size),fill=color)
    label(20,14,"KIMO / VERIFIED OPTICAL HANDOFF",16,"#9ed7dc")
    label(20,41,"Deep colored transmission survives the flat compositing handoff.",27)
    for i,(name,a,note) in enumerate([
        ("01   ORIGINAL DEEP COMPOSITE",direct,"One optical sweep through authored glass"),
        ("02   REVIEWED FLAT OVER",composite,"Glass FLOAT plate OVER opaque stock"),
        ("03   EXPLICIT REVERSED ORDER",reverse,"Opaque stock in front, original pixels exact"),
    ]):
        x=20+i*438
        label(x,90,name,16,"#f7cb91");im.paste(disp(a),(x,117));label(x,363,note,16)
    label(20,403,f"{metrics['verified_flat_channel_pixels']:,} exact independent flat channel-pixels; {W*H:,} original pixels exact when reversed.",20,"#b1d5d2")
    label(20,435,"Source: bellergy / CC0. The prior deep stage has authored geometry; flat handoff uses explicit order, not depth inference.",15,"#aab9c5")
    im.save(path)


def run(call,stock,out):
    out.mkdir(exist_ok=False,parents=True)
    deep=out/"native_deep_inputs"
    baseline=deep_run(call,stock,deep)
    source=source_rgb(stock)
    background=out/"background_sdk.exr";background_plate(source,background)
    glass=deep/"glass_flat.exr"
    plate_sha=[sha(glass),sha(background)]
    direct,_=read(deep/"scene_flat.exr")
    gl,al=read(glass)
    expected=(gl.astype(np.float64)+(1.-al[:,:,1:].astype(np.float64))*source.astype(np.float64)).astype(np.float32)
    result=[]
    for name,order in [("glass_over_stock",[glass,background]),("stock_over_glass",[background,glass])]:
        target=out/(name+".exr")
        receipt=call("composite_chromatic_exr",plates=[dict(source_path=str(p),sha256=sha(p)) for p in order],path=str(target))
        assert receipt["input_consumed_bytes_and_final_full_sha_verified"] and receipt["sha256"]==sha(target)
        rgb,alpha=read(target)
        compare=expected if name=="glass_over_stock" else source
        assert np.array_equal(rgb.view(np.uint32),compare.view(np.uint32))
        assert np.array_equal(alpha,np.ones_like(alpha))
        result.append(rgb)
    assert plate_sha==[sha(glass),sha(background)]
    deep_difference=float(np.max(np.abs(result[0]-direct)))
    # The earlier flatten of the glass and its transparency was rounded once
    # to FLOAT32. A chain cannot recover those lost sub-ULP bits. Compare
    # exact stored-flat oracle above, and bounded one-pass difference here.
    assert deep_difference<3e-7
    metrics=dict(stock_sha256=STOCK_SHA,verified_flat_channel_pixels=2*W*H*7,
                 exact_rgb_and_alpha_against_stored_flat_oracle=True,
                 original_pixels_exact_when_reversed=W*H,max_abs_vs_one_pass_deep=deep_difference,
                 native_deep_metrics=baseline)
    render_panel(out/"chromatic-over-stock.png",source,direct,result[0],result[1],metrics)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("kimo_mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path)
    a=p.parse_args();sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(a.kimo_mcp.resolve()),timeout=120) as k:
        print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

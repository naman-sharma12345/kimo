#!/usr/bin/env python3
"""Larger native RGB-grain study from controlled flats on genuine CC0 stock."""
import argparse
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import calibrated_camera_grain_stock_proof as proof

W,H,N,NOUT=480,270,8,3


def fixture(stock):
    proof.W=W;proof.H=H;proof.N=N;proof.NOUT=NOUT
    # Separate lower-amplitude controlled calibration for a subtler visible
    # finish; change actual measured capture inputs, not fitted thresholds.
    proof.READ=proof.READ*.25;proof.SHOT=proof.SHOT*.25
    proof.plate.W=W;proof.plate.H=H
    source=[];masks=[]
    y,x=np.mgrid[:H,:W]
    for i in range(NOUT):
        rgb=.95*proof.plate.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",1.35+i*.4)+.025
        # Controlled clean photo crop; protect the first strip and roll in
        # grain across a feathered amplitude boundary. Crop all noise in
        # display-only enlarged detail, not in the native model.
        m=np.clip((x-28)/12.,0,1).astype(np.float32)
        m[-6:]=0.
        rgb[2,2]=[-0.,2.25,-.13]
        source.append(proof.opaque(rgb));masks.append(proof.opaque(np.repeat(m[:,:,None],3,axis=2)))
    fl={"low_flat":proof.gauss_stack(proof.LEVELS[0],34201,count=N),
        "high_flat":proof.gauss_stack(proof.LEVELS[1],34202,count=N),
        "heldout_flat":proof.gauss_stack(proof.LEVELS[2],34203,count=N),
        "target":np.array(source),"amplitude_mask":np.array(masks)}
    return fl


def panel(out,f,actual,stats):
    # Show exact native stills, plus useful large detail of grain/distribution.
    im=Image.new("RGB",(1000,770),"#101923");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=25);text=ImageFont.load_default(size=16)
    d.text((16,12),"KIMO / Measured stock grain study",font=title,fill="#e7f4fa")
    d.text((16,46),"Controlled lower-noise calibration | real CC0 plates | selective native grain",font=text,fill="#a9c6d7")
    src=f["target"][0];got=actual[0]
    for j,(label,a) in enumerate([("Original target",src),("Native measured grain",got)]):
        x=16+j*488;d.text((x,78),label,font=text,fill="#eef5fa");im.paste(proof.plate.display(a),(x,101))
    # Wave/sky fine-texture detail and physically measured difference.
    box=(170,30,290,110)
    d.text((16,391),"Original detail 4x",font=text,fill="#e6f0f8")
    d.text((504,391),"Native grain detail 4x",font=text,fill="#e6f0f8")
    im.paste(proof.plate.display(src).crop(box).resize((480,320),Image.Resampling.NEAREST),(16,414))
    im.paste(proof.plate.display(got).crop(box).resize((480,320),Image.Resampling.NEAREST),(504,414))
    d.text((16,744),f"Protected {stats['exact_protected_pixels']:,} pixels exact; independent output covariance error {stats['max_covariance_error']:.3g}; spatial lag error {stats['max_spatial_error']:.3g}.",font=text,fill="#a9dfd2")
    im.save(out/"comparison.png")
    proof.plate.display(got).save(out/"native-stock-grain.png")


def run(binary,stock,out):
    out.mkdir();frames=fixture(stock);inputs=proof.write_roles(out,frames)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(binary),timeout=360) as k:
        r=k.call(proof.TOOL,inputs=inputs,dest_dir=str(out/"native"),
                 low_level=proof.LEVELS[0],high_level=proof.LEVELS[1],heldout_level=proof.LEVELS[2],seed=f"{proof.SEED:016x}",**proof.GATES)
        assert r["published"]
    actual=proof.output_files(out/"native")
    stats=proof.independent_output(frames["target"],frames["amplitude_mask"],actual)
    panel(out,frames,actual,stats)
    p={"binary_sha256":proof.sha(binary),"stats":stats,"native_result":r,"stock_provenance":proof.PROVENANCE,
       "comparison_sha256":proof.sha(out/"comparison.png"),"actual_png_sha256":proof.sha(out/"native-stock-grain.png")}
    (out/"proof.json").write_text(json.dumps(p,indent=2)+"\n")
    print(json.dumps({k:v for k,v in p.items() if k not in ("native_result",)},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

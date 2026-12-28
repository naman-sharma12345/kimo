#!/usr/bin/env python3
"""One actual reviewed native deep delivery; two independent real CC0 video
backdrops. All original deep records were authored for the optical proof,
not inferred from video. Reopen every plane and refuse late substitutions.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import threading

import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
from deep_delivery_reference import (ROOT,FIRST,TOOL,request,check_delivery,composite,replay,sha)
from chromatic_finish_reference import read_rgb,write_background
from deep_paired_stock import W,H,STOCK_SHA

GAIN=(6.,1.5,4.)
MOUNTAIN_SHA="594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6"
def mountain_frames(path):
    assert sha(path)==MOUNTAIN_SHA
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-an","-vf",
        f"select=eq(n\\,0)+eq(n\\,2)+eq(n\\,4)+eq(n\\,6),scale={W}:{H}:flags=lanczos","-fps_mode","passthrough",
        "-pix_fmt","rgb48le","-f","rawvideo","-"])
    v=np.frombuffer(raw,dtype="<u2").reshape(4,H,W,3).astype(np.float64)/65535.
    lin=np.where(v<=.04045,v/12.92,((v+.055)/1.055)**2.4).astype(np.float32)
    assert len({hashlib.sha256(x.tobytes()).hexdigest() for x in lin})==4
    return lin
def late(call,src,out,collision=False):
    source=list(src);copy=out/("collision-copy.exr" if collision else "late-copy.exr");shutil.copyfile(source[0],copy);source[0]=copy
    target=out/("collision" if collision else "same-stat")
    raw=copy.read_bytes();stamp=copy.stat();changed=bytearray(raw);changed[-1]^=1
    stop=threading.Event();acted=threading.Event();errors=[]
    def alter():
        try:
            while not stop.wait(.001):
                if any(p.is_file() for p in out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):
                    if collision:
                        target.mkdir();(target/"external-master.txt").write_bytes(b"competing committed original")
                    else:
                        copy.write_bytes(changed);os.utime(copy,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                        assert copy.stat().st_mtime_ns==stamp.st_mtime_ns and copy.stat().st_size==stamp.st_size
                    acted.set();return
        except Exception as e:errors.append(str(e))
    before=call("get_project");history=call("history_list")
    t=threading.Thread(target=alter);t.start()
    try:
        try:call(TOOL,**request(source,target,W,H,GAIN,tile=[64,32]))
        except RuntimeError as e:
            assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("published despite late change")
    finally:
        stop.set();t.join()
        if not collision:copy.write_bytes(raw);os.utime(copy,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not errors and call("get_project")==before and call("history_list")==history
    assert sha(copy)==sha(src[0]) and not list(out.glob(".kimo-deep-delivery-*"))
    if collision:assert sorted(p.name for p in target.iterdir())==["external-master.txt"] and (target/"external-master.txt").read_bytes()==b"competing committed original"
    else:assert not target.exists()
    return True
def panel(path,backs_a,backs_b,renders_a,renders_b,metrics):
    im=Image.new("RGB",(1356,933),"#101b25");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,c="#dceaf3"):d.text((x,y),s,fill=c,font=ImageFont.load_default(size=n))
    def disp(v):
        v=np.clip(v[:,:,:3],0,1);v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055);return Image.fromarray(np.uint8(np.round(v*255)))
    text(17,9,"KIMO / VERIFIED ORIGINAL DEEP EXR DELIVERY",17,"#86d6d1")
    text(17,35,"Deliver the actual graded deep samples, not a baked picture.",26)
    for i in range(4):
        x=17+334*i
        for y,title,p in [(83,"A / CC0 ocean plate",backs_a[i]),(289,"Native recomposite A",renders_a[i]),
                          (495,"B / CC0 Mount Hood plate",backs_b[i]),(701,"Native recomposite B",renders_b[i])]:
            text(x,y,title,15,"#eed2a0");im.paste(disp(p),(x,y+23))
    text(17,916,f"{metrics['native_sample_words_exact']:,} ordered native sample words independently checked. Identical deep delivery on two reviewed moving backgrounds.",15,"#8edbd4")
    im.save(path)
def run(call,folder,mountain,out):
    out.mkdir(parents=True,exist_ok=False)
    assert (folder/"stock.sha256").read_text()==STOCK_SHA
    src=[folder/f"deep-{i}.exr" for i in range(4)];backs=[folder/f"back-{i}.exr" for i in range(4)]
    inputs={p:sha(p) for p in src+backs}
    alternate=mountain_frames(mountain);new_b=[]
    for i,b in enumerate(alternate):
        p=out/f"mountain-back-{i}.exr";write_background(p,b,attrs=dict(kimoPlateFrame=FIRST+i));new_b.append(p)
    dest=out/"graded-native-deep-sequence"
    receipt=call(TOOL,**request(src,dest,W,H,GAIN,tile=[64,32]))
    delivered,expected,words=check_delivery(src,dest,receipt,GAIN)
    hashes={p:sha(p) for p in delivered}
    _,first,as_=composite(call,delivered,expected,backs,out/"ocean-finished",W,H)
    br,second,bs_=composite(call,delivered,expected,new_b,out/"mountain-finished",W,H)
    assert all(np.any(a!=b) for a,b in zip(first,second))
    replayed=replay(call,out/"mountain-finished",br,second,out,W,H)
    # The actual independent downstream oracle checks the full raster; direct
    # OpenEXR SDK compares every sample even where output is currently hidden.
    shared_transmission=[]
    for a,b in zip(json.loads((out/"ocean-finished"/"provenance.json").read_text())["frames"],
                   json.loads((out/"mountain-finished"/"provenance.json").read_text())["frames"]):
        shared_transmission.append(a["transmission_r_g_b_general_f64le_sha256"]==b["transmission_r_g_b_general_f64le_sha256"])
    assert all(shared_transmission)
    assert all(sha(p)==v for p,v in inputs.items()) and all(sha(p)==v for p,v in hashes.items())
    metrics=dict(sdk=exr.__version__,native_sample_words_exact=words,stock_ocean_sha256=STOCK_SHA,stock_mountain_sha256=MOUNTAIN_SHA,
        credits="CC0 1.0 bellergy (Aerial Shot Of Sea With Speedboat), Pastelitodepapa (Mt Hood Aerial View)",
        actual_native_deep_inputs_not_inferred=True,full_rgb_and_general_transmission_hashes_invariant=all(shared_transmission),
        ocean_native_finish=as_,mountain_native_finish=bs_,native_editorial_replay_words_exact=replayed,
        late_same_stat_original_rejected=late(call,src,out),competing_output_preserved=late(call,src,out,True))
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipt.json").write_text(json.dumps(receipt,indent=2))
    panel(out/"native-deep-delivery-stock.png",[read_rgb(p)[0] for p in backs],alternate,first,second,metrics)
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--inputs",type=Path,required=True);p.add_argument("--mountain",type=Path,required=True);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.inputs.resolve(),a.mountain.resolve(),a.out.resolve()),indent=2))

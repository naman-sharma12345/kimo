#!/usr/bin/env python3
"""Real CC0 authored optical layers -> standard native multipart delivery ->
direct native joint/group consumption without unpacking/re-encoding."""
import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import threading

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_multipart_shot_reference import (ROOT,FIRST,LAYERS,TOOL,PLATE_TOOL,GROUP_TOOL,
    mixed,request,direct_args,check,shot,group_request,compare_native,optical_proof,replay,sha,read_beauty)
from chromatic_id_partitions_stock import W,H,INDICES,STOCK_SHA,footage,make_frame


def race(call,source,backs,out,typ):
    direct=typ=="direct-source";collision=typ=="destination"
    label="competing-destination" if collision else ("late-shared-multipart" if direct else "late-pack-source")
    if direct:
        original=source[0];copy=out/(label+"-copy.exr");shutil.copyfile(original,copy)
        modified=[copy,*source[1:]];args=direct_args(modified,backs,out/label,W,H,grouped=True);tool=GROUP_TOOL
    else:
        original=source[0]["Core"];copy=out/(label+"-copy.exr");shutil.copyfile(original,copy)
        modified=[dict(source[0],Core=copy),*source[1:]];args=request(modified,out/label,W,H);tool=TOOL
    raw=copy.read_bytes();stamp=copy.stat();target=out/label
    stop=threading.Event();acted=threading.Event();errors=[]
    def alter():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:
                    target.mkdir();(target/"competing-master").write_bytes(b"independently committed shot")
                else:
                    b=bytearray(raw);b[-1]^=1;copy.write_bytes(b);os.utime(copy,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert copy.stat().st_size==stamp.st_size and copy.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:errors.append(str(e))
    project,history=call("get_project"),call("history_list");th=threading.Thread(target=alter);th.start()
    try:
        try:call(tool,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("published despite late changed shared original/destination")
    finally:
        stop.set();th.join()
        if not collision:copy.write_bytes(raw);os.utime(copy,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not errors and not list(out.glob(".kimo-deep-delivery-*"))
    assert call("get_project")==project and call("history_list")==history and sha(copy)==sha(original)
    if collision:assert list(target.iterdir())==[target/"competing-master"] and (target/"competing-master").read_bytes()==b"independently committed shot"
    else:assert not target.exists()
    return True


def panel(path,frames,before,after,metrics):
    im=Image.new("RGB",(1200,850),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a):
        v=np.clip(a[:,:,:3],0.,1.);s=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,8,"KIMO / STANDARD NATIVE MULTIPART SHOT TURNOVER",15,"#85cec7")
    text(16,34,"One standard EXR per frame. All original deep parts retained.",25)
    for y,s in [(74,"CC0 original ocean backing"),(310,"Native joint render from three separate original plate files"),(546,"Native joint render from one reviewed standard multipart EXR per frame")]:
        text(16,y,s,16,"#e9ce97" if y>74 else "#cddde5")
    for i,(a,b,c) in enumerate(zip(frames,before,after,strict=True)):
        for y,v in [(94,a),(330,b),(566,c)]:im.paste(disp(v),(16+396*i,y))
    text(16,800,"Exact native parts: Core / scanline NONE · Flare / tiled ZIPS · Veil / scanline ZIPS",15,"#9ad3d1")
    text(16,825,f"{metrics['packed_payload_bytes_exact']:,} original stored count/sample payload bytes preserved. Ocean footage: bellergy / CC0 1.0.",14,"#a0b9c2")
    im.save(path)


def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    frames=footage(stock)
    staging=out/"authored";staging.mkdir()
    original,backs,masks=zip(*(make_frame(staging,f,i) for i,f in enumerate(frames)))
    src=[]
    for i,row in enumerate(original):
        parts={}
        for n,p in row.items():
            dst=out/f"{n}-{i}.exr";mixed(p,dst,n,{"Core":"none","Flare":"tile","Veil":"zips"}[n]);parts[n]=dst
        src.append(parts)
    reviewed={p:sha(p) for row in src for p in row.values()}|{p:sha(p) for p in backs}
    package=out/"native-multipart-shot";r=call(TOOL,**request(src,package,W,H));packed,files=check(r,package,src)
    separate=out/"separate";a=call(PLATE_TOOL,**shot(src,backs,separate,W,H))
    direct=out/"direct";b=call(PLATE_TOOL,**direct_args(files,backs,direct,W,H))
    compare_native(separate,direct,a,b)
    separate_group=out/"separate-materials";c=call(GROUP_TOOL,**group_request(src,backs,separate_group,W,H))
    direct_group=out/"direct-materials";d=call(GROUP_TOOL,**direct_args(files,backs,direct_group,W,H,True))
    compare_native(separate_group,direct_group,c,d)
    group_metrics,after=optical_proof(d,direct_group,files,backs,W,H,True)
    before=[read_beauty(separate/"beauty"/row["file"]) for row in a["package"]["manifest"]["frames"]]
    for i,row in enumerate(b["package"]["manifest"]["frames"]):
        assert (direct/"beauty"/row["file"]).read_bytes()==(direct_group/"beauty"/row["file"]).read_bytes()
    outside=[];changed=[]
    for bg,render,mask in zip(frames,after,masks,strict=True):
        diff=np.any(bg.view(np.uint32)!=render[:,:,:3].view(np.uint32),axis=2)
        assert not diff[~mask].any() and diff.sum()>1000
        outside.append(int((~mask).sum()));changed.append(int(diff.sum()))
    assert all(sha(p)==h for p,h in reviewed.items())
    metrics=dict(stock_sha256=STOCK_SHA,source="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),
        native_packed=packed,multipart_direct_independent_optical=group_metrics,
        separate_part_and_multipart_picture_and_named_output_byte_identical=True,
        outside_original_pixels_exact=outside,picture_changed_pixels=changed,
        late_same_stat_original_rejected=race(call,src,backs,out,"original-source"),
        late_same_stat_shared_multipart_rejected=race(call,files,backs,out,"direct-source"),
        racing_destination_preserved=race(call,src,backs,out,"destination"),
        native_timeline_replay_words=replay(call,direct_group/"beauty",{"package":d["package"]["manifest"]["beauty"]},after,out,W,H),
        scope="actual original native authored renderer-like optical parts, packaged as standard multipart and directly consumed; stock supplies backing only")
    (out/"receipt.json").write_text(json.dumps(r,indent=2));(out/"evidence.json").write_text(json.dumps(metrics,indent=2));panel(out/"native-multipart-shot-turnover.png",frames,before,after,packed)
    return metrics

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

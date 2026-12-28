#!/usr/bin/env python3
"""Actual W30 graded native CC0 proof shot, now change only the authored
colored pane's homogeneous volumetric density. Two native deep deliveries
are recomposited over both real CC0 ocean and mountain moving backgrounds.
Independent SDK compares every ordered original sample and 200-digit optical
model; no captured/inferred geometry or fabricated stock depth.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import threading

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_density_reference import ROOT,FIRST,TOOL,request,check_density,selected_mask,selection_ids,load,sha,composite,replay
from deep_paired_stock import W,H,STOCK_SHA

SELECTION=[dict(asset="foreground",material="glass")]
THIN=.25
DENSE=4.5
MOUNTAIN_SHA="594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6"
def late(call,source,out,collision=False):
    src=list(source);temp=out/("race-copy.exr" if collision else "late-copy.exr");shutil.copyfile(src[0],temp);src[0]=temp
    target=out/("competing-output" if collision else "late-original")
    old=temp.read_bytes();stamp=temp.stat();bad=bytearray(old);bad[-1]^=1
    stop=threading.Event();mutated=threading.Event();errors=[]
    def change():
        try:
            while not stop.wait(.001):
                if any(p.is_file() for p in out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):
                    if collision:
                        target.mkdir();(target/"previous-master").write_bytes(b"independently committed")
                    else:
                        temp.write_bytes(bad);os.utime(temp,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                        assert temp.stat().st_size==stamp.st_size and temp.stat().st_mtime_ns==stamp.st_mtime_ns
                    mutated.set();return
        except Exception as e:errors.append(str(e))
    project=call("get_project");hist=call("history_list")
    th=threading.Thread(target=change);th.start()
    try:
        try:call(TOOL,**request(src,target,W,H,DENSE,SELECTION,tile=[64,32]))
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("published invalid revised density shot")
    finally:
        stop.set();th.join()
        if not collision:temp.write_bytes(old);os.utime(temp,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert mutated.is_set() and not errors and not list(out.glob(".kimo-deep-delivery-*"))
    assert call("get_project")==project and call("history_list")==hist and sha(temp)==sha(source[0])
    if collision:assert list(target.iterdir())==[target/"previous-master"] and (target/"previous-master").read_bytes()==b"independently committed"
    else:assert not target.exists()
    return True
def masks(source):
    _,a,_=load(source);ids=selection_ids(source,SELECTION)
    select=np.zeros(W*H,bool);opaque=np.zeros(W*H,bool)
    for i,v in enumerate(a["A"].flat):
        if v is None:continue
        chosen=selected_mask(a,i,ids)
        select[i]=chosen.any()
        if select[i]:opaque[i]=any(chosen[j] and all(a[k].flat[i][j]==1 for k in ("A","AR","AG","AB")) for j in range(len(v)))
    return select.reshape(H,W),opaque.reshape(H,W)
def transmission_hashes(output):
    p=json.loads((output/"provenance.json").read_text())
    return [x["transmission_r_g_b_general_f64le_sha256"] for x in p["frames"]]
def panel(path,thin_a,dense_a,thin_b,dense_b,stats):
    im=Image.new("RGB",(1356,989),"#101b25");d=ImageDraw.Draw(im)
    def text(x,y,s,n=15,c="#d7e9f3"):d.text((x,y),s,fill=c,font=ImageFont.load_default(size=n))
    def disp(v):
        rgb=np.clip(v[:,:,:3],0,1);s=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055);return Image.fromarray(np.uint8(np.round(s*255)))
    text(17,10,"KIMO / NATIVE DEEP VOLUME DENSITY",17,"#92ddd6")
    text(17,36,"Same original glass volume. Change the optical density, not a flat opacity slider.",25)
    for i in range(4):
        x=17+i*334
        for y,t,a in [(83,"Ocean / 0.25x density",thin_a[i]),(289,"Ocean / 4.5x density",dense_a[i]),
                      (495,"Mount Hood / 0.25x density",thin_b[i]),(701,"Mount Hood / 4.5x density",dense_b[i])]:
            text(x,y,t,16,"#efd2a0");im.paste(disp(a),(x,y+23))
        text(x,916,f"{stats['changed_inside_volume_pixels'][i]:,} interior pixels revised",14,"#9dd8d7")
        text(x,937,f"{stats['opaque_rim_pixels_unchanged'][i]:,} truly opaque rim pixels preserved",13,"#c5d7dd")
    text(17,970,"Actual native EXR finishes on CC0 ocean and mountain footage. Original geometry, sample counts and IDs are preserved.",15,"#8ccece")
    im.save(path)
def run(call,prior,background_folder,out):
    out.mkdir(parents=True,exist_ok=False)
    stock=json.loads((prior/"evidence.json").read_text())
    assert stock["stock_ocean_sha256"]==STOCK_SHA and stock["stock_mountain_sha256"]==MOUNTAIN_SHA
    d=prior/"graded-native-deep-sequence";m=json.loads((d/"manifest.json").read_text())
    src=[d/f["file"] for f in m["frames"]]
    assert len(src)==4 and all(sha(p)==f["sha256"] for p,f in zip(src,m["frames"]))
    a=[background_folder/f"back-{i}.exr" for i in range(4)];b=[prior/f"mountain-back-{i}.exr" for i in range(4)]
    assert (background_folder/"stock.sha256").read_text()==STOCK_SHA
    originals={p:sha(p) for p in src+a+b}
    measured={};renders=[];trans=[]
    for name,scale in [("thin",THIN),("dense",DENSE)]:
        dest=out/(name+"-native-deep")
        r=call(TOOL,**request(src,dest,W,H,scale,SELECTION,tile=[64,32]))
        delivered,expected,s=check_density(src,dest,r,scale,SELECTION)
        assert s["frames_selected_opacity_modified"]==4
        (out/(name+"-receipt.json")).write_text(json.dumps(r,indent=2))
        aa=out/(name+"-ocean");bb=out/(name+"-mountain")
        ra,xa,sa=composite(call,delivered,expected,a,aa,W,H)
        rb,xb,sb=composite(call,delivered,expected,b,bb,W,H)
        assert transmission_hashes(aa)==transmission_hashes(bb)
        trans.append(transmission_hashes(aa));measured[name]=dict(native=s,ocean=sa,mountain=sb);renders.extend([xa,xb])
        if name=="dense":replayed=replay(call,bb,rb,xb,out,W,H)
    assert all(x!=y for x,y in zip(*trans))
    ta,tb,da,db=renders;changed=[];rim=[];outside=[]
    for i,p in enumerate(src):
        s,o=masks(p)
        diff=np.any(ta[i].view(np.uint32)!=da[i].view(np.uint32),axis=2)
        diff2=np.any(tb[i].view(np.uint32)!=db[i].view(np.uint32),axis=2)
        assert np.any(diff) and not np.any(diff[~s]) and not np.any(diff[o]) and not np.any(diff2[~s]) and not np.any(diff2[o])
        changed.append(int(diff.sum()));rim.append(int(o.sum()));outside.append(int((~s).sum()))
    assert all(sha(p)==v for p,v in originals.items())
    stats=dict(independent_density_oracle="200 decimal digits",scope="authored native colored glass volume; no inferred geometry",stock_sources=stock["credits"],
        measurements=measured,changed_inside_volume_pixels=changed,opaque_rim_pixels_unchanged=rim,outside_selection_pixels_exact=outside,
        complete_rgb_general_transmission_hashes_change_with_density_not_backdrop=True,native_editorial_replay_words_exact=replayed,
        late_same_stat_source_rejected=late(call,src,out),competing_destination_preserved=late(call,src,out,True))
    (out/"evidence.json").write_text(json.dumps(stats,indent=2));panel(out/"native-deep-volume-density-stock.png",ta,da,tb,db,stats)
    return stats
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--previous-proof",type=Path,required=True);p.add_argument("--backgrounds",type=Path,required=True);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.previous_proof.resolve(),a.backgrounds.resolve(),a.out.resolve()),indent=2))

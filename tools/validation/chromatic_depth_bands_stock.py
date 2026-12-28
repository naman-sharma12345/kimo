#!/usr/bin/env python3
"""Native chromatic depth-band reconstruction/removal on real CC0 Mt Hood
frames. All fog, luminous ribbons, optical depths and material identities
are independently authored, never reconstructed from flat footage.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys
import threading

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_depth_bands_reference import (ROOT,FIRST,TOOL,CUTS,rec_light,author,rec,write,no_rgb,
    request,check,project,finish,recombine_measure,write_background,replay,sha)
from chromatic_contributions_stock import footage,MOUNTAIN_SHA,W,H,INDICES


def make_frame(out,bg,i):
    y,x=np.mgrid[:H,:W]
    u=(x-W*.50-.7*i)/H;v=(y-H*.37)/H
    t=np.arctan2(v,u);radius=np.hypot(u,v)
    # Three crossing luminous polar ribbons and a genuinely absorbing fog
    # interval. Different depths overlap, so image-space masks cannot model
    # their relative per-component visibility.
    a=np.clip(np.exp(-((radius-.26)/.025)**2)*(.66+.34*np.sin(4*t+.26*i)**2),0,1)
    r2=np.hypot(.91*u+.42*v,(-.42*u+.91*v)/.55)
    b=np.clip(np.exp(-((r2-.30)/.022)**2)*(.7+.3*np.cos(3*t-.3*i)**2),0,1)
    c=np.clip((.28-radius)/.055,0,1)*np.clip(.2+.8*np.cos(t*1.5+.2*i)**2,0,1)
    d=np.clip((.31-radius)/.05,0,1)*np.clip((u+.04)/.16,0,1)
    mask=np.maximum.reduce((a,b,c,d))>.012
    grid=[];veil=[]
    def light(z,zb,amt,opacity,rgb,id_):
        f=np.float32(np.array(rgb)*amt)
        key=np.float32(f*.5);fill=np.float32(f*.25);rim=np.float32(f*.125)
        return rec_light(z,zb,tuple(amt*x for x in opacity),tuple(f),id_,tuple(fill),tuple(key),tuple(rim))
    for yy in range(H):
        for xx in range(W):
            aa,bb,cc,dd=(float(v[yy,xx]) for v in (a,b,c,d))
            row=[]
            if aa>.012:row.append(light(1.2,5.8,aa,(.12,.32,.48,.4),(.12,.86,1.52),0))
            if bb>.012:row.append(light(2.2,7.2,bb,(.61,.18,.08,.45),(1.53,.42,.055),1))
            if cc>.012:row.append(light(3.3,6.25,cc,(.62,.3,.14,.22),(.16,.28,.52),2))
            grid.append(row)
            veil.append([rec(2.8,5.2,(.7*dd,.3*dd,.075*dd,.31*dd),(0.,0.,0.),1)] if dd>.012 else [])
    # Authored depths must be exactly representable in input's mixed native
    # FLOAT/HALF channels, but the SDK author intentionally quantizes frame 1.
    src=out/f"original-{i}.exr";author(src,grid,W,H,i)
    vraw=out/f"veil-original-{i}.exr";v=out/f"veil-{i}.exr"
    write(vraw,veil,W,H,i);no_rgb(vraw,v)
    back=out/f"back-{i}.exr";write_background(back,bg,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))
    return src,v,back,mask


def late(call,sources,out,collision=False):
    label="competing-output" if collision else "late-original"
    copy=out/(label+"-copy.exr");shutil.copyfile(sources[0],copy)
    src=[copy,*sources[1:]];dest=out/label
    raw=copy.read_bytes();st=copy.stat()
    stop=threading.Event();acted=threading.Event();errors=[]
    def race():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/band_00/frame_{FIRST+1:08}.exr")):continue
                if collision:
                    dest.mkdir();(dest/"original-master").write_bytes(b"competing native shot")
                else:
                    corrupt=bytearray(raw);corrupt[-1]^=1;copy.write_bytes(corrupt);os.utime(copy,ns=(st.st_atime_ns,st.st_mtime_ns))
                    assert copy.stat().st_size==st.st_size and copy.stat().st_mtime_ns==st.st_mtime_ns
                acted.set();return
        except Exception as e:errors.append(str(e))
    before,history=call("get_project"),call("history_list")
    args=request(src,dest,CUTS,W,H)
    t=threading.Thread(target=race);t.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("published despite late change")
    finally:
        stop.set();t.join()
        if not collision:copy.write_bytes(raw);os.utime(copy,ns=(st.st_atime_ns,st.st_mtime_ns))
    assert acted.is_set() and not errors and not list(out.glob(".kimo-deep-delivery-*"))
    assert call("get_project")==before and call("history_list")==history and sha(copy)==sha(sources[0])
    if collision:assert list(dest.iterdir())==[dest/"original-master"] and (dest/"original-master").read_bytes()==b"competing native shot"
    else:assert not dest.exists()
    return True


def panel(path,frames,a,b,c):
    img=Image.new("RGB",(1200,1065),"#141a23");d=ImageDraw.Draw(img)
    def text(x,y,s,n=16,col="#d1e0e8"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(rgb):
        v=np.clip(rgb[:,:,:3],0,1);s=np.where(v<=.0031308,v*12.92,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,8,"KIMO / CHROMATIC ORIGINAL DEPTH SLAB TURNOVER",15,"#7fced1")
    text(16,34,"Split original fog and light volumes by physical depth, then revise the shot.",25)
    for y,n in [(74,"Original CC0 mountain plate"),(310,"Native original full optical shot"),(546,"Native recombination of three independently delivered depth bands"),(782,"Native art-directed shot: remove only middle depth band")]:
        text(16,y,n,16,"#eacb97" if y>74 else "#c8dce2")
    for i,(f,x,y,z) in enumerate(zip(frames,a,b,c,strict=True)):
        for top,view in [(94,f),(330,x),(566,y),(802,z)]:img.paste(disp(view),(16+i*396,top))
    text(16,1038,"Mt Hood Aerial View / Pastelitodepapa / CC0. Original authored 3D depth intervals and optics; no depth inferred from stock.",13,"#adbdc6")
    img.save(path)


def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    frames=footage(stock);assert len({hashlib.sha256(p.tobytes()).hexdigest() for p in frames})==len(frames)
    src,veil,backs,masks=zip(*(make_frame(out,b,i) for i,b in enumerate(frames)))
    prior={p:sha(p) for p in [*src,*veil,*backs]}
    dest=out/"depth-bands";r=call(TOOL,**request(src,dest,CUTS,W,H));native,paths=check(r,dest,src,CUTS)
    core=project(call,src,out,"full-core")
    splits={n:project(call,p,out,n) for n,p in paths.items()}
    ra,a,ta,ma=finish(call,dict(Core=core,Veil=veil),backs,out/"original-render",W,H)
    rb,b,tb,mb=finish(call,dict(splits,Veil=veil),backs,out/"recombined-render",W,H)
    skip=dict(splits);del skip["band_01"]
    rc,c,tc,mc=finish(call,dict(skip,Veil=veil),backs,out/"art-directed-render",W,H)
    delta=recombine_measure(a,b,ta,tb)
    assert delta["max_error_relative_to_rgb_or_unity"]<=2e-6 and delta["max_transmission_change"]<=2e-7
    changed=[];outside=[]
    for orig,combined,edited,mask in zip(a,b,c,masks,strict=True):
        diff=np.any(combined.view(np.uint32)!=edited.view(np.uint32),axis=2)
        assert diff.sum()>300 and not diff[~mask].any()
        assert not np.any(orig[~mask].view(np.uint32)!=combined[~mask].view(np.uint32))
        changed.append(int(diff.sum()));outside.append(int((~mask).sum()))
    assert all(sha(p)==h for p,h in prior.items())
    stats=dict(stock_sha256=MOUNTAIN_SHA,source="Mt Hood Aerial View / Pastelitodepapa / CC0 1.0",source_frame_indices=list(INDICES),
        native=native,original_optical=ma,recombined_optical=mb,art_directed_optical=mc,measured_recombine_rounding=delta,
        changed_middle_band_pixels=changed,exact_outside_region=outside,
        late_same_stat_rejected=late(call,src,out),racing_destination_preserved=late(call,src,out,True),
        replay_words=replay(call,out/"art-directed-render"/"beauty",{"package":rc["package"]["manifest"]["beauty"]},c,out,W,H),
        scope="three authored native optical depth bands with associated original radiance and IDs, and recorded group words; real stock supplies no depth")
    (out/"evidence.json").write_text(json.dumps(stats,indent=2));(out/"receipt.json").write_text(json.dumps(r,indent=2));panel(out/"native-depth-band-turnover.png",frames,a,b,c)
    return stats

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

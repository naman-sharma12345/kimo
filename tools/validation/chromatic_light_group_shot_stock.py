#!/usr/bin/env python3
"""Recorded key/fill/rim adjustment on selected authored hero material under
independently colored original extinction, over original licensed stock.
All group radiance and optical geometry are authored, not inferred from video.
"""
import argparse
import json
import hashlib
import os
from pathlib import Path
import shutil
import sys
import threading

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_light_group_shot_reference import (ROOT,FIRST,TOOL,STOCK_GAINS,
    rec_light,author,rec,write,no_rgb,request,check,projection,finish,
    assert_transmission_equal,write_background,replay,sha)
from chromatic_id_partitions_stock import footage,STOCK_SHA,W,H,INDICES


def make_frame(out,picture,i):
    y,x=np.mgrid[:H,:W]
    u=(x-W*.50-2.*i)/H;v=(y-H*.43)/H
    t=np.arctan2(v,u);r=np.hypot(u,v)
    a=np.clip(np.exp(-((r-.235)/.018)**2)*(.7+.3*np.sin(4*t+.4*i)**2)+.37*np.exp(-((r-.204)/.008)**2),0.,1.)
    ellipse=np.hypot(.89*u+.45*v,(-.45*u+.89*v)/.54)
    b=np.clip(np.exp(-((ellipse-.285)/.017)**2)*(.7+.3*np.cos(3*t-.3*i)**2),0.,1.)
    glass=np.clip((.25-r)/.027,0,1)*(.3+.7*np.clip(.5+.5*np.sin(t+i*.22),0,1))
    changed=(a>.01);activity=changed|(b>.01)|(glass>.01)
    grid=[];hold=[]
    for yy in range(H):
        for xx in range(W):
            aa,bb,gg=(float(s[yy,xx]) for s in (a,b,glass))
            row=[]
            if aa>.01:
                fill=np.float32(aa*np.array([.045,.22,.68]))
                key=np.float32(aa*np.array([1.65,.4,.22]))
                rim=np.float32(aa*np.array([.12,.35,.18]))
                residual=np.float32(aa*np.array([.04,.06,.02]))
                beauty=(fill.astype(np.float64)+key+rim+residual).astype(np.float32)
                row.append(rec_light(1.8,5.8,tuple(aa*d for d in (.42,.14,.32,.6)),tuple(beauty),0,tuple(fill),tuple(key),tuple(rim)))
            if bb>.01:
                fill=np.float32(bb*np.array([.16,.08,.015]))
                key=np.float32(bb*np.array([1.2,.72,.045]))
                rim=np.float32(bb*np.array([.17,.26,.03]))
                beauty=(fill.astype(np.float64)+key+rim+bb*np.array([.02,.05,.03])).astype(np.float32)
                z=1.2 if u[yy,xx]>0 else 4.2
                row.append(rec_light(z,z+1.85,tuple(bb*d for d in (.3,.35,.08,.4)),tuple(beauty),1,tuple(fill),tuple(key),tuple(rim)))
            grid.append(row)
            hold.append([rec(2.2,5.15,tuple(gg*d for d in (.76,.3,.09,.42)),(0.,0.,0.),2)] if gg>.01 else [])
    light=out/f"light-{i}.exr";author(light,grid,W,H,i)
    tmp=out/f"veil-original-{i}.exr";veil=out/f"veil-{i}.exr";write(tmp,hold,W,H,i);no_rgb(tmp,veil)
    bg=out/f"back-{i}.exr";write_background(bg,picture,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))
    return light,veil,bg,changed,activity


def late(call,source,out,collision):
    # Mutate a private same-stat copy only, after a later shot frame begins.
    label="competing-output" if collision else "late-source"
    copy=out/(label+"-copy.exr");shutil.copyfile(source[0],copy)
    src=[copy,*source[1:]];target=out/label
    raw=copy.read_bytes();st=copy.stat()
    stop=threading.Event();acted=threading.Event();errors=[]
    def race():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:
                    target.mkdir();(target/"prior-master").write_bytes(b"independent committed master")
                else:
                    change=bytearray(raw);change[-1]^=1;copy.write_bytes(change);os.utime(copy,ns=(st.st_atime_ns,st.st_mtime_ns))
                    assert copy.stat().st_size==st.st_size and copy.stat().st_mtime_ns==st.st_mtime_ns
                acted.set();return
        except Exception as e:errors.append(str(e))
    before,history=call("get_project"),call("history_list")
    args=request(src,target,STOCK_GAINS,W,H,tile=[64,32])
    t=threading.Thread(target=race);t.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("published despite late changed source")
    finally:
        stop.set();t.join()
        if not collision:copy.write_bytes(raw);os.utime(copy,ns=(st.st_atime_ns,st.st_mtime_ns))
    assert acted.is_set() and not errors and not list(out.glob(".kimo-deep-delivery-*"))
    assert call("get_project")==before and call("history_list")==history and sha(copy)==sha(source[0])
    if collision:assert list(target.iterdir())==[target/"prior-master"] and (target/"prior-master").read_bytes()==b"independent committed master"
    else:assert not target.exists()
    return True


def panel(path,originals,before,after,masks):
    im=Image.new("RGB",(1200,1065),"#141923");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ed"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(rgb):
        rgb=np.clip(rgb[:,:,:3],0,1);s=np.where(rgb<=.0031308,rgb*12.92,1.055*rgb**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,9,"KIMO  /  CHROMATIC ORIGINAL RECORDED-LIGHT GROUPS",15,"#84c8d1")
    text(16,34,"Change the hero material’s stored key and fill; preserve its depth and extinction.",24)
    for y,label in [(74,"CC0 original plate"),(310,"Native original light groups"),(546,"Native revised selected light groups"),(782,"Exact changed pixels (display mask, not inferred geometry)")]:
        text(16,y,label,16,"#eacb97" if y>74 else "#d6e8ed")
    for i,(bg,orig,edited,mask) in enumerate(zip(originals,before,after,masks,strict=True)):
        left=16+396*i;display=np.repeat(mask[:,:,None],3,axis=-1).astype(np.float32)*np.array([.2,.85,1.])
        for y,v in [(94,bg),(330,orig),(566,edited),(802,display)]:
            im.paste(disp(v),(left,y))
    text(16,1038,"Native FLOAT proof. Independently authored light AOVs and material geometry. Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0.",13,"#adbdc6")
    im.save(path)


def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    frames=footage(stock)
    assert len({hashlib.sha256(a.tobytes()).hexdigest() for a in frames})==len(frames)
    src,veil,backs,masks,activity=zip(*(make_frame(out,frame,i) for i,frame in enumerate(frames)))
    prior={p:sha(p) for p in [*src,*veil,*backs]}
    delivery=out/"retained-native-light-groups";r=call(TOOL,**request(src,delivery,STOCK_GAINS,W,H,tile=[64,32]))
    native,edited=check(r,delivery,src,STOCK_GAINS)
    core=[projection(call,p,out/f"before-optical-{i}.exr") for i,p in enumerate(src)]
    changed=[projection(call,p,out/f"after-optical-{i}.exr") for i,p in enumerate(edited)]
    before,ba,measure_a=finish(call,core,veil,backs,out/"before-finished",W,H)
    after,bb,measure_b=finish(call,changed,veil,backs,out/"after-finished",W,H)
    assert_transmission_equal(out/"before-finished",out/"after-finished",before,after)
    stats=dict(stock_sha256=STOCK_SHA,source="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),
        native=native,original_optical=measure_a,edited_optical=measure_b,full_rgb_general_transmission_exact=True,
        unchanged_outside_selected_pixels=[],picture_changed_pixels=[])
    display=[]
    for a,b,mask,act in zip(ba,bb,masks,activity,strict=True):
        diff=np.any(a.view(np.uint32)!=b.view(np.uint32),axis=2)
        assert np.count_nonzero(diff)>500 and not diff[~mask].any()
        display.append(diff);stats["unchanged_outside_selected_pixels"].append(int((~mask).sum()));stats["picture_changed_pixels"].append(int(diff.sum()))
    assert all(sha(p)==h for p,h in prior.items())
    stats["late_same_stat_original_rejected"]=late(call,src,out,False)
    stats["racing_destination_preserved"]=late(call,src,out,True)
    stats["exact_timeline_replay_words"]=replay(call,out/"after-finished"/"beauty",{"package":after["package"]["manifest"]["beauty"]},bb,out,W,H)
    stats["scope"]="operator-authored original key, fill and rim for selected hero and unselected prop, independently authored chromatic absorber; no inferred relighting or geometry"
    (out/"evidence.json").write_text(json.dumps(stats,indent=2));(out/"receipt.json").write_text(json.dumps(r,indent=2))
    panel(out/"native-chromatic-recorded-light-shot.png",frames,ba,bb,display)
    return stats

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

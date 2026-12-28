#!/usr/bin/env python3
"""Four actual CC0 bellergy boat frames used as reviewed opaque backgrounds.
Two authored original deep IDs identify a boat region and a neon wake; an
authored intervening chromatic pane and opaque rim remain unselected. This
is an optical fixture, not recovered 3D geometry from the flat stock.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import threading

import numpy as np
import OpenEXR as exr
from chromatic_finish_stock import stocks
from chromatic_finish_reference import write_background
from deep_paired_stock import W,H,STOCK_SHA
from deep_object_sequence_reference import FIRST,ROOT,replay,sha
from chromatic_object_grade_reference import rec,write,oracle,request,compare,TOOL

GAIN=(6.,1.5,4.)
def authored(i,src):
    y,x=np.mgrid[:H,:W]+.5;cx,cy=106.+i*2.,71.+i*.35
    hero=np.rint(np.clip(1.25-np.hypot((x-cx)/9,(y-cy)/4.5),0,1)*24)/32.
    u=(x-(cx-20.))*.98+(y-(cy+2.))*.19;v=-(x-(cx-20.))*.19+(y-(cy+2.))*.98
    wake=np.rint(np.clip(1.2-np.hypot(u/26,v/4.8),0,1)*12)/32.
    px=x-((77+i*7.)+(y-75.)*.22);py=y-72.
    pane=(abs(px)<17)&(abs(py)<33);rim=pane&((abs(px)>14)|(abs(py)>30))
    sel=(hero+wake)>0;hidden=sel&rim
    # Foreground has distinct optical extinctions in the RGB basis. General
    # A cannot produce the correct filtered wake, even with a matching matte.
    grid=[]
    for j,rgb in enumerate(src.reshape(-1,3)):
        q=[];b=float(hero.flat[j]);w=float(wake.flat[j])
        if b:q.append(rec(4,4,(b,)*4,rgb*b,0))
        if w:
            a=(w*.25,w*.75,w*.5,w*.5);light=(rgb*.65+np.array([.24,.42,.76],np.float32))*w
            q.append(rec(5,7,a,light,2))
        if pane.flat[j]:
            a=(1.,)*4 if rim.flat[j] else (.875,.25,.5,.125)
            light=np.array([.018,.20,.37])*np.array(a[:3])
            q.append(rec(1,3,a,light,1))
        grid.append(q)
    return grid,sel,hidden
def prepare(stock,folder):
    folder.mkdir(parents=True,exist_ok=False)
    frames=stocks(stock)
    for i,src in enumerate(frames):
        grid,sel,hidden=authored(i,src)
        write(folder/f"deep-{i}.exr",grid,W,H,i=i)
        write_background(folder/f"back-{i}.exr",src,np.ones((H,W),np.float32) if i%2 else None,
            compression=exr.PIZ_COMPRESSION if i%2 else exr.ZIP_COMPRESSION,attrs=dict(kimoPlateFrame=FIRST+i))
    (folder/"stock.sha256").write_text(sha(stock))
def verify_late(call,sources,backs,out,which):
    # Change a disposable *copy* of an already-consumed reviewed file while a
    # later frame is being written; restore original size and timestamps.
    src=list(sources);bg=list(backs);slots=src if which=="deep" else bg
    old=slots[0];temp=out/f"late-{which}-copy.exr";shutil.copyfile(old,temp);slots[0]=temp
    target=out/f"late-{which}-refused";q=request(src,bg,target,W,H,GAIN)
    raw=temp.read_bytes();stamp=temp.stat();altered=bytearray(raw);altered[-1]^=1
    stop=threading.Event();mutated=threading.Event();fault=[]
    def alter():
        try:
            while not stop.wait(.001):
                if any(p.is_file() for p in out.glob(f".kimo-verified-sequence-*/frame_{FIRST+1:08}.exr")):
                    temp.write_bytes(altered);os.utime(temp,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert temp.stat().st_size==stamp.st_size and temp.stat().st_mtime_ns==stamp.st_mtime_ns
                    mutated.set();return
        except Exception as e:fault.append(str(e))
    th=threading.Thread(target=alter);th.start()
    before=call("get_project");hist=call("history_list")
    try:
        try:call(TOOL,**q)
        except RuntimeError as e:assert "original bytes changed before shot publication" in str(e),(which,e)
        else:raise AssertionError("published an old review")
    finally:
        stop.set();th.join();temp.write_bytes(raw);os.utime(temp,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert mutated.is_set() and not fault and not target.exists() and not list(out.glob(".kimo-verified-sequence-*"))
    assert sha(temp)==sha(old) and call("get_project")==before and call("history_list")==hist
    return True
def panel(path,frames,unity,graded,stats):
    from PIL import Image,ImageDraw,ImageFont
    im=Image.new("RGB",(1360,855),"#111b25");d=ImageDraw.Draw(im)
    def label(x,y,t,size=16,col="#dcecef"):d.text((x,y),t,fill=col,font=ImageFont.load_default(size=size))
    def disp(v):
        v=np.clip(v[:,:,:3],0,1);v=np.where(v<=.0031308,v*12.92,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(v*255)))
    label(18,12,"KIMO   /   ORIGINAL DEEP OBJECT COLOR     /     FOUR STOCK FRAMES",17,"#8bdad7")
    label(18,40,"The wake changes. The glass keeps its original transmission.",27)
    for i,(src,flat,out) in enumerate(zip(frames,unity,graded)):
        x=18+i*335;label(x,90,f"01  /  STOCK FRAME {i+1}",14,"#edce94");im.paste(disp(src),(x,112))
        label(x,313,"02  /  NATIVE, NO GAIN",14,"#edce94");im.paste(disp(flat),(x,335))
        label(x,534,"03  /  NATIVE, BOAT + WAKE GRADED",14,"#edce94");im.paste(disp(out),(x,556))
        crop=(68,61,133,88);detail=disp(out).crop(crop).resize((195,81),Image.Resampling.NEAREST);im.paste(detail,(x+125,746))
        label(x,753,"Detail 3x",14,"#a9c3d0");label(x,775,f"{stats['protected'][i]:,} outside",13,"#a9c3d0");label(x,791,"pixels unchanged",13,"#a9c3d0")
    label(18,831,"CC0 footage; authored boat/wake IDs, depths and glass. Display-only linear to sRGB; FLOAT outputs retain HDR.",15,"#91d1d4")
    im.save(path)
def run(call,stock,folder,out):
    out.mkdir(parents=True,exist_ok=False)
    assert (folder/"stock.sha256").read_text()==sha(stock)==STOCK_SHA
    src=[folder/f"deep-{i}.exr" for i in range(4)];bg=[folder/f"back-{i}.exr" for i in range(4)]
    checks={p:sha(p) for p in src+bg};f=stocks(stock);gains=[(1.,1.,1.),GAIN]
    outputs=[];measured={};hashes=[]
    for label,g in zip(["unity","grade"],gains):
        dest=out/label;result=call(TOOL,**request(src,bg,dest,W,H,g))
        want=[oracle(s,b,W,H,g) for s,b in zip(src,bg)]
        a,measured[label]=compare(result,dest,want);outputs.append(a)
        hashes.append([r["transmission_r_g_b_general_f64le_sha256"] for r in result["proof"]["frames"]])
        if label=="grade":
            measured["exact_native_timeline_replay_words"]=replay(call,dest,result,a,out,W,H)
            (out/"native-receipt.json").write_text(json.dumps(result,indent=2))
    assert hashes[0]==hashes[1];protected=[];changed=[];blocked=[]
    for i,(a,b) in enumerate(zip(*outputs)):
        _,sel,hide=authored(i,f[i]);diff=np.any(a.view(np.uint32)!=b.view(np.uint32),axis=2)
        assert not np.any(diff[~sel]) and not np.any(diff[hide]);assert np.any(diff)
        protected.append(int((~sel).sum()));blocked.append(int(hide.sum()));changed.append(int(diff.sum()))
    assert sum(blocked)>0 and all(v>0 for v in changed)
    negative={s:verify_late(call,src,bg,out,s) for s in ("deep","backing")}
    assert all(sha(p)==v for p,v in checks.items())
    metrics=dict(sdk=exr.__version__,stock_source="CC0 bellergy",stock_sha256=STOCK_SHA,
        fixture="authored deep records and IDs, not captured/inferred scene depth",measurements=measured,
        transmission_all_four_hashes_unchanged=True,protected=protected,changed=changed,
        opaque_rim_protected_selected_pixels=blocked,late_same_stat_source_and_background_substitutions_rejected=negative)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));panel(out/"chromatic-object-stock.png",f,*outputs,metrics)
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--stock",type=Path,required=True);p.add_argument("--inputs",type=Path,required=True)
    p.add_argument("--prepare",action="store_true");p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.prepare:prepare(a.stock.resolve(),a.inputs.resolve())
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.inputs.resolve(),a.out.resolve()),indent=2))

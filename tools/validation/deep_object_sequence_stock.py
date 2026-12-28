#!/usr/bin/env python3
"""Real CC0 stock authored as scalar deep sample records with explicitly
assigned stable IDs, moving panes and selected boat/wake. Verify actual native
associated contributions, complete original beauty and saved editable replay
against independent SDK f64 optical model. Not an inferred deep reconstruction.
Usage: deep_object_sequence_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_DIR
"""
import argparse
import json
import os
import shutil
import threading
import time
import sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
from chromatic_finish_stock import stocks
from deep_paired_stock import W,H,STOCK_SHA
from deep_object_sequence_reference import ROOT,FIRST,RECORD,IDS,NAMES,MATERIAL,SELECTION,sample,write,oracle,request,compare_package,replay,sha,read_rgba
ALL=[dict(asset=n,material=m) for n,m in zip(NAMES,MATERIAL)]
def authored(i,src):
    y,x=np.mgrid[:H,:W]+.5;cx,cy=106.+i*2.,71.+i*.35
    wh=np.rint(np.clip(1.25-np.hypot((x-cx)/9,(y-cy)/4.5),0,1)*24.)/32.
    u=(x-(cx-20.))*.98+(y-(cy+2.))*.19;v=-(x-(cx-20.))*.19+(y-(cy+2.))*.98
    we=np.rint(np.clip(1.20-np.hypot(u/26.,v/4.8),0,1)*12.)/32.
    # Authored planar pane traverses the boat at an oblique angle over the
    # four actual stock frames. A translucent body and opaque thin frame
    # independently extinguish selected point/volume contributions.
    px=x-((77+i*7.)+(y-75.)*.22);py=y-72.
    pane=(abs(px)<17)&(abs(py)<33)
    rim=pane&((abs(px)>14)|(abs(py)>30))
    opacity=np.where(rim,1.,np.where(pane,.5,0.)).astype(np.float32)
    pane_rgb=np.array([.14,.42,.62],np.float32)
    grid=[];selected=hidden=0
    for j,rgb in enumerate(src.reshape(-1,3)):
        bg=sample(9.,9.,1.,rgb,3);p=[bg]
        hero=float(wh.flat[j]);edge=float(we.flat[j])
        if hero:p.append(sample(4.,4.,hero,rgb*hero,0))
        if edge:p.append(sample(5.,7.,edge,rgb*edge,2))
        a=float(opacity.flat[j])
        if a:p.append(sample(1.,3.,a,pane_rgb*a,1))
        if hero or edge:
            selected+=1
            if a==1.:hidden+=1
        # Deliberately original reverse depth record order.
        grid.append(p)
    return grid,selected,hidden

def verify_late_original_refusal(call,sources,out):
    # Mutate the first reviewed original only AFTER the second output frame
    # begins in the private stage. The first source snapshot has thus been
    # consumed, independently verified and disposed; only the final
    # all-original guard should reject this old-hash/same-stat decoy.
    first=out/"late-guard-copy.exr";shutil.copyfile(sources[0],first)
    originals=[first,*sources[1:]];target=out/"late-refused"
    q=request(originals,target,W,H);raw=first.read_bytes();stamp=first.stat()
    changed=bytearray(raw);changed[-1]^=1
    stop=threading.Event();did_mutate=threading.Event();errors=[]
    def alter():
        try:
            while not stop.wait(.001):
                for stage in out.glob(".kimo-verified-sequence-*"):
                    if (stage/f"frame_{FIRST+1:08}.exr").is_file():
                        first.write_bytes(changed);os.utime(first,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                        assert first.stat().st_size==stamp.st_size and first.stat().st_mtime_ns==stamp.st_mtime_ns
                        did_mutate.set();return
        except Exception as e:errors.append(e)
    thread=threading.Thread(target=alter);thread.start()
    try:
        try:call("render_verified_deep_object_sequence",**q)
        except RuntimeError as e:
            assert "original bytes changed before shot publication" in str(e),str(e)
        else:raise AssertionError("late same-stat original mutation unexpectedly published")
    finally:
        stop.set();thread.join()
        first.write_bytes(raw);os.utime(first,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert did_mutate.is_set() and not errors and not target.exists()
    assert sha(first)==q["frames"][0]["sha256"]
    assert not any(p.name.startswith(".kimo-verified-sequence-") for p in out.iterdir())
    return True

def panel(path,frames,full,visible,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def display(x):
        x=np.clip(x[:,:,:3],0,1);x=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(x*255)))
    im=Image.new("RGB",(1344,909),"#121b23");d=ImageDraw.Draw(im)
    def text(x,y,s,size=18,col="#e2edf3"):d.text((x,y),s,fill=col,font=ImageFont.load_default(size=size))
    text(20,12,"KIMO / NATIVE DEEP OBJECT CONTRIBUTION SHOT",16,"#91d7de")
    text(20,41,"Actual original-sample color under intervening optical extinction.",24)
    for i,src in enumerate(frames):
        x=16+i*332
        for y,title,img in [(104,f"Original CC0 / frame {i+1}",src),(316,"Native full deep composite",full[i]),(528,"Native selected contribution",visible[i])]:
            text(x,y-24,title,17,"#f0cc8a");im.paste(display(img),(x,y))
        rgba=visible[i];crop=(54,47,147,97)
        im.paste(display(rgba).crop(crop).resize((320,125),Image.Resampling.NEAREST),(x,733))
        text(x,712,"Visible object / wake detail",15,"#afc8d3")
        text(x,864,f"{metrics['hidden_selected_pixels_per_frame'][i]} selected pixels fully occluded",13,"#adc4cf")
    text(20,888,f"{metrics['associated_exact_words']:,} exact native selected FLOAT words; deep samples authored from stock, not inferred depth.",17,"#a0dee3")
    im.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False);srcdir=out/"reviewed-deep";srcdir.mkdir()
    frames=stocks(stock);sources=[];counts=[];hidden=[];totals=[]
    for i,rgb in enumerate(frames):
        grid,n,occluded=authored(i,rgb);p=srcdir/f"object_{FIRST+i}.exr";write(p,grid,W,H,i=i)
        sources.append(p);counts.append(n);hidden.append(occluded);totals.append(sum(map(len,grid)))
    assert all(n>0 for n in counts) and sum(hidden)>0
    original={p:sha(p) for p in sources}
    expected=[oracle(p)[0] for p in sources];want_full=[oracle(p,all_ids=True)[0] for p in sources]
    target=out/"visible-contribution";receipt=call("render_verified_deep_object_sequence",**request(sources,target,W,H))
    actual,stats=compare_package(receipt,target,sources,expected)
    full_target=out/"all-original-contributions";full_receipt=call("render_verified_deep_object_sequence",**request(sources,full_target,W,H,selection=ALL))
    full,full_stats=compare_package(full_receipt,full_target,sources,want_full,selection=ALL,selected_indices=range(4))
    assert [int(np.count_nonzero(f[:,:,3])) for f in actual]==[a-b for a,b in zip(counts,hidden)]
    assert all(np.array_equal(f[:,:,3],np.ones((H,W),np.float32)) for f in full)
    replay_count=replay(call,target,receipt,actual,out,W,H)
    late_refused=verify_late_original_refusal(call,sources,out)
    assert all(sha(p)==v for p,v in original.items())
    metrics=dict(sdk=exr.__version__,source="CC0 bellergy flat stock plus independently authored native deep boat/wake IDs and occluding pane, not inferred geometry",stock_sha256=STOCK_SHA,
        original_frames=4,source_sample_records_per_frame=totals,selected_pixels_per_frame=counts,hidden_selected_pixels_per_frame=hidden,
        depth_occlusion_preserved=True,**stats,full_deep_composite=full_stats,native_editable_replay_RGBA_words_exact=replay_count,late_same_stat_original_refused_atomically=late_refused,originals_unchanged=True)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"native-receipts.json").write_text(json.dumps(receipt,indent=2))
    panel(out/"deep-object-shot-stock.png",frames,full,actual,metrics);return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("mcp",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

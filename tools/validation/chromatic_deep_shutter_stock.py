#!/usr/bin/env python3
"""Actual licensed moving stock assigned a controlled held source-bin grid,
separately authored moving optical parts, native exact temporal exposure.
"""
import argparse,copy,json,os,shutil,subprocess,sys,threading
from pathlib import Path
from fractions import Fraction
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
import chromatic_id_partitions_stock as authored
from chromatic_deep_shutter_reference import (ROOT,FIRST,K,LAYERS,TOOL,clock,original_back,request,check,sha,read_rgb)
from chromatic_depth_bands_reference import round_native
from deep_object_sequence_reference import replay
STOCK_SHA=authored.STOCK_SHA
W,H=128,72
INDICES=(0,12,24,60,72,84,120,132,144)
RESPONSE=(1,2,3)
STABLE_STRIP=10

def footage(path):
    assert sha(path)==STOCK_SHA
    select="+".join(f"eq(n\\,{n})" for n in INDICES)
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-an","-vf",f"select={select},scale={W}:{H}:flags=lanczos","-fps_mode","passthrough","-pix_fmt","rgb48le","-f","rawvideo","-"])
    code=np.frombuffer(raw,"<u2").reshape(len(INDICES),H,W,3).astype(np.float64)/65535.
    return np.where(code<=.04045,code/12.92,((code+.055)/1.055)**2.4).astype(np.float32)
def prep(stock,out):
    frames=footage(stock);authored.W=W;authored.H=H
    rows=[];raws=[];masks=[]
    for i in range(3):
        group=[];backings=[];phase_masks=[]
        for j in range(K):
            bg=frames[i*K+j].copy()
            # Controlled exact static strip, copied from actual original
            # phase-zero stock pixels. Everywhere else is actual moving
            # source footage, not an invented background.
            bg[:,:STABLE_STRIP]=frames[i*K,:,:STABLE_STRIP]
            raw_dir=out/f"phase-author-{i}-{j}";raw_dir.mkdir()
            original,_,mask=authored.make_frame(raw_dir,bg,i*2+j*3)
            src={}
            for n,p in original.items():
                dst=out/f"{n}-{i}-{j}.exr"
                with exr.File(str(p),separate_channels=True) as f:
                    hdr=f.header();hdr.update(clock(i,j));exr.File(hdr,f.channels()).write(str(dst))
                src[n]=dst
            back=out/f"moving-back-{i}-{j}.exr";original_back(back,bg,i,j)
            group.append(dict(plate=src,back=back));backings.append(bg);phase_masks.append(mask)
        rows.append(group);raws.append(backings);masks.append(np.logical_or.reduce(phase_masks))
    return rows,raws,masks

def native_race(call,rows,out,kind):
    collision=kind=="destination";bg=kind=="backing"
    label="competing-dest" if collision else ("same-stat-original-backing" if bg else "same-stat-original-deep")
    qrows=copy.deepcopy(rows);src=rows[0][0]["back"] if bg else rows[0][0]["plate"]["Core"]
    path=out/(label+"-copy.exr");shutil.copyfile(src,path)
    if bg:qrows[0][0]["back"]=path
    else:qrows[0][0]["plate"]["Core"]=path
    raw=path.read_bytes();stamp=path.stat();target=out/label
    stop=threading.Event();acted=threading.Event();fail=[]
    def alter():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:target.mkdir();(target/"independent-master").write_bytes(b"other studio work")
                else:
                    changed=bytearray(raw);changed[-1]^=1;path.write_bytes(changed);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert path.stat().st_size==stamp.st_size and path.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:fail.append(str(e))
    before=call("get_project");hist=call("history_list");args=request(qrows,target,W,H,weights=RESPONSE)
    t=threading.Thread(target=alter);t.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("native shutter published despite late source/destination race")
    finally:
        stop.set();t.join()
        if not collision:path.write_bytes(raw);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not fail and sha(path)==sha(src)
    assert call("get_project")==before and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
    if collision:assert list(target.iterdir())==[target/"independent-master"] and (target/"independent-master").read_bytes()==b"other studio work"
    else:assert not target.exists()
    return True
def panel(path,raws,pics,naive,centers):
    im=Image.new("RGB",(1200,1280),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a):
        v=np.clip(a[:,:,:3],0.,1.);s=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,8,"KIMO / REVIEWED NATIVE DEEP SHUTTER EXPOSURE",15,"#83c7c1")
    text(16,34,"Three original time samples per output frame; no cross-time depth merge",23)
    for y,s in [(74,"Original CC0 backing at middle held bin (source images differ across all three bins)"),(310,"Actual native shutter exposure: separately solve each time, exact response 1:2:3"),(546,"Independent middle-bin-only diagnostic (motion integration omitted)"),(782,"Diagnostic wrong approach: mean RGB transmission times mean moving backing"),(1018,"Absolute moving-backing covariance error of shortcut x 8 (display heat map)")]:
        text(16,y,s,16,"#e7cd96" if y>74 else "#cddde5")
    for i,(a,b,n,c) in enumerate(zip(raws,pics,naive,centers,strict=True)):
        diff=np.clip(abs(b[:,:,:3]-n)*8,0,1)
        for y,v in [(94,a[1]),(330,b),(566,c),(802,n),(1038,diff)]:im.paste(disp(v),(16+396*i,y))
    text(16,1260,"Actual native FLOAT result. Stock: bellergy / CC0 1.0; controlled held-bin assignment and separately authored moving deep scenes.",13,"#a8b9c5")
    im.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False);rows,raws,masks=prep(stock,out)
    reviewed={p:sha(p) for row in rows for phase in row for p in [*phase["plate"].values(),phase["back"]]}
    dest=out/"native-shutter";r=call(TOOL,**request(rows,dest,W,H,weights=RESPONSE))
    metrics,utility,pictures,naive,centers=check(r,dest,rows,RESPONSE,w=W,h=H)
    outside=[];stable=[];changed=[]
    for b,p,mask in zip(raws,pictures,masks,strict=True):
        exact=np.array([round_native(sum(Fraction(float(b[j].flat[k]))*RESPONSE[j] for j in range(K))/sum(RESPONSE)) for k in range(W*H*3)],np.float32).reshape(H,W,3)
        same=np.any(p[:,:,:3].view(np.uint32)!=exact.view(np.uint32),axis=2)
        assert not same[~mask].any() and np.array_equal(p[:,:STABLE_STRIP,:3].view(np.uint32),b[0][:,:STABLE_STRIP,:].view(np.uint32))
        assert same.sum()>300
        outside.append(int((~mask).sum()));stable.append(H*STABLE_STRIP);changed.append(int(same.sum()))
    assert metrics["naive_covariance_error"]>1e-5 and metrics["center_bin_only_error"]>.02
    assert all(sha(p)==h for p,h in reviewed.items())
    metrics.update(stock_sha256=STOCK_SHA,license="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),
        exact_outside_weighted_real_backing_pixels=outside,exact_static_real_stock_strip_pixels=stable,modified_optical_pixels=changed,
        late_same_stat_original_deep_refused=native_race(call,rows,out,"deep"),
        late_same_stat_original_backing_refused=native_race(call,rows,out,"backing"),
        competing_destination_preserved=native_race(call,rows,out,"destination"),
        exact_native_timeline_replay_words=replay(call,dest/"beauty",{"package":r["package"]["manifest"]["beauty"]},pictures,out,W,H),
        scope="actual distinct licensed stock frames assigned a controlled reviewed held source-bin grid; actual authored moving deep renderer-like phases, not sensor-captured high-rate exposure or inferred geometry")
    track=call("add_track")["track_id"];pr=call("get_project");hist=call("history_list")
    try:call("ingest_verified_exr_sequence",directory=str(dest),manifest_sha256=sha(dest/"manifest.json"),track_id=track,record_start_frame=0)
    except RuntimeError as e:assert "invalid EXR sequence manifest" in str(e),e
    else:raise AssertionError("temporal utility allowed as an ordinary picture")
    assert call("get_project")==pr and call("history_list")==hist
    metrics["utility_picture_import_refused"]=True
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipt.json").write_text(json.dumps(r,indent=2))
    panel(out/"native-deep-shutter-stock.png",raws,pictures,naive,centers)
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

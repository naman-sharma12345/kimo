#!/usr/bin/env python3
"""Licensed CC0 stock AP1 backings; original native Rec709 deep optical parts.
All real picture and full matrix/utility words are checked independently.
"""
import argparse,json,os,shutil,sys,threading
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_affine_transport_reference import (ROOT,FIRST,TOOL,APPLY,basis,target_back,request,check,
    apply_request,check_apply,sha,read_beauty)
from chromatic_id_partitions_stock import W,H,INDICES,STOCK_SHA,footage,make_frame
from chromatic_contributions_stock import late_refusal
from deep_object_sequence_reference import FPS,RECORD,read_rgba,raw_sha

def convert(rgb,source,target):
    m=np.asarray(basis(source,target)[0],np.float64)
    return np.einsum("ij,hwj->hwi",m,rgb.astype(np.float64)).astype(np.float32)
def replay(call,dest,receipt,pictures,out):
    call("new_project",width=W,height=H,fps=FPS,render_quality="current")
    call("set_color_pipeline",settings=dict(enabled=True,working_gamut=3,input_gamut=3,input_transfer=0,tone_map=False,gamut_compress=False))
    track=call("add_track")["track_id"];before=call("get_project");hist=call("history_list")
    q=dict(directory=str(dest),manifest_sha256=receipt["manifest_sha256"],track_id=track,record_start_frame=RECORD)
    plan=call("ingest_verified_exr_sequence",**q,dry_run=True);assert call("get_project")==before and call("history_list")==hist
    r=call("ingest_verified_exr_sequence",**q);assert r["frames"]==plan["frames"]
    for i,row in enumerate(r["frames"]):assert row["decoded_straight_rgba_f32le_sha256"]==raw_sha(pictures[i])
    after=call("get_project");call("undo");assert call("get_project")==before;call("redo");assert call("get_project")==after
    p=out/"affine-native.kimo";call("save_project",path=str(p))
    for label in ("timeline-native","timeline-reloaded"):
        if label.endswith("reloaded"):call("load_project",path=str(p))
        call("export_scene_linear_exr_sequence",dest_dir=str(out/label),start_frame=RECORD,frame_count=len(pictures),alpha_mode="associated")
        for i,x in enumerate(pictures):
            got=read_rgba(out/label/f"frame_{RECORD+i:08}.exr")
            assert np.array_equal(got.view(np.uint32),x.view(np.uint32)),(label,i,float(abs(got-x).max()))
    return sum(x.size for x in pictures)*2
def apply_race(call,src,backs,out,collision=False):
    label="apply-competing-dest" if collision else "apply-late-utility"
    copy=out/(label+"-package");shutil.copytree(src,copy)
    p=copy/f"frame_{FIRST:08}.exr";raw=p.read_bytes();stamp=p.stat()
    target=out/label;stop=threading.Event();acted=threading.Event();errors=[]
    def alter():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-verified-sequence-*/frame_{FIRST+1:08}.exr")):continue
                if collision:target.mkdir();(target/"competing").write_bytes(b"independent master")
                else:
                    r=bytearray(raw);r[-1]^=1;p.write_bytes(r);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert p.stat().st_size==stamp.st_size and p.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:errors.append(str(e))
    project=call("get_project");hist=call("history_list");args=apply_request(copy,backs,target)
    t=threading.Thread(target=alter);t.start()
    try:
        try:call(APPLY,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("stored transport published despite changed source/competing output")
    finally:
        stop.set();t.join()
        if not collision:p.write_bytes(raw);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not errors and sha(p)==sha(src/p.name)
    assert call("get_project")==project and call("history_list")==hist and not list(out.glob(".kimo-verified-sequence-*"))
    if collision:assert list(target.iterdir())==[target/"competing"] and (target/"competing").read_bytes()==b"independent master"
    else:assert not target.exists()
    return True
def panel(path,backs,pics,utilities):
    im=Image.new("RGB",(1200,1040),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a):
        v=np.clip(convert(a[:,:,:3],3,0),0,1);s=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,8,"KIMO / FULL RGB AFFINE CHROMATIC DEEP TRANSPORT",15,"#83c7c1")
    text(16,34,"Renderer Rec.709 optical plates to ACEScg scene-linear finish",25)
    for y,s in [(74,"Actual CC0 ocean backing, independently converted to ACEScg"),(310,"Actual native target-gamut finish, complete signed 3x3 optical transport"),(546,"Diagnostic wrong approach: retain three original diagonal transmissions in ACEScg"),(782,"Absolute visible error of diagonal shortcut x 4 (heat map)")]:
        text(16,y,s,16,"#e7cd96" if y>74 else "#cddde5")
    for i,(a,b,u) in enumerate(zip(backs,pics,utilities,strict=True)):
        naive=u[:,:,:3]+u[:,:,12:15]*a
        dif=np.clip(abs(b[:,:,:3]-naive)*4,0,1)
        for y,v in [(94,a),(330,b),(566,naive),(802,dif)]:im.paste(disp(v),(16+396*i,y))
    text(16,1021,"Actual FLOAT engine outputs; display-only conversion. Ocean: bellergy / CC0 1.0; separately authored deep optical elements.",13,"#a8b9c5")
    im.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False);source_dir=out/"authored";source_dir.mkdir()
    rgb=footage(stock);parts,_,masks=zip(*(make_frame(source_dir,f,i) for i,f in enumerate(rgb)))
    backs=[];target_rgb=[]
    for i,f in enumerate(rgb):
        converted=convert(f,0,3);target_rgb.append(converted);p=out/f"ap1-back-{i}.exr";target_back(p,converted,3,i);backs.append(p)
    originals={p:sha(p) for row in parts for p in row.values()}|{p:sha(p) for p in backs}
    dest=out/"native-affine";r=call(TOOL,**request(parts,backs,dest,W,H,3))
    metrics,pictures,utilities=check(r,dest,parts,backs,3,W,H)
    applied=out/"stored-applied";a=call(APPLY,**apply_request(dest,backs,applied));applied_metrics,applied_pictures=check_apply(a,applied,utilities,backs,pictures)
    outside=[];changed=[]
    for b,p,v,mask in zip(target_rgb,pictures,applied_pictures,masks,strict=True):
        diff=np.any(p[:,:,:3].view(np.uint32)!=b.view(np.uint32),axis=2)
        assert not diff[~mask].any() and np.array_equal(v[:,:,:3][~mask].view(np.uint32),b[~mask].view(np.uint32)) and diff.sum()>1000
        outside.append(int((~mask).sum()));changed.append(int(diff.sum()))
    assert metrics["nonzero_cross_transport_pixels"]>1000 and metrics["naive_diagonal_max_abs_difference"]>.01
    assert all(sha(p)==h for p,h in originals.items())
    metrics.update(stock_sha256=STOCK_SHA,license="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),stored_apply=applied_metrics,
        outside_target_backing_pixels_exact=outside,changed=changed,source_basis="lin_rec709_scene",target_basis="lin_ap1_scene",scope="actual native separately authored deep optics; CC0 footage supplies opaque target backing only",
        late_backing_refused=late_refusal(call,parts,backs,out,False,tool=TOOL,make_request=request,width=W,height=H),
        competing_direct_destination_preserved=late_refusal(call,parts,backs,out,True,tool=TOOL,make_request=request,width=W,height=H),
        late_shared_utility_refused=apply_race(call,dest,backs,out),
        competing_apply_destination_preserved=apply_race(call,dest,backs,out,True),
        native_target_timeline_replay_words=replay(call,applied,a["package"],applied_pictures,out))
    track=call("add_track")["track_id"];project=call("get_project");hist=call("history_list")
    try:call("ingest_verified_exr_sequence",directory=str(dest),manifest_sha256=sha(dest/"manifest.json"),track_id=track,record_start_frame=0)
    except RuntimeError as e:assert "invalid EXR sequence manifest" in str(e),e
    else:raise AssertionError("utility mistaken for an ordinary picture")
    assert call("get_project")==project and call("history_list")==hist
    metrics["utility_picture_import_refused"]=True
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipts.json").write_text(json.dumps({"render":r,"apply":a},indent=2))
    panel(out/"native-affine-transport-stock.png",target_rgb,pictures,utilities)
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

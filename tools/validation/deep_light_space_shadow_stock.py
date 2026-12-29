#!/usr/bin/env python3
"""Real licensed stock controls an explicitly authored receiver/direct group.
Actual native external light-space deep maps shadow original camera-deep
point records, preserving other camera-depth/opacity/ID/native words.
"""
import argparse,json,os,shutil,sys,threading
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import chromatic_id_partitions_stock as authored
from deep_light_space_shadow_reference import (ROOT,FIRST,TOOL,blocker,camera_record,map_author,receiver_author,request,check,sha,read_rgb,projection,finish)
from chromatic_id_partitions_reference import author
from chromatic_object_grade_reference import rec
from chromatic_finish_reference import write_background
from deep_object_sequence_reference import replay
W,H,MW,MH=128,72,64,36
STOCK_SHA=authored.STOCK_SHA;INDICES=authored.INDICES
def prep(stock,out):
    authored.W=W;authored.H=H;frames=authored.footage(stock)
    receivers=[];maps=[];backs=[];veils=[];outside=[]
    for i,bg in enumerate(frames):
        # Independently authored directional light-space absorbing objects.
        # Overlapping cyan/amber volume wedges and an opaque thin accent,
        # moving on the exact light texel grid rather than guessing stock depth.
        maps_grid=[]
        for y in range(MH):
            for x in range(MW):
                u=(x-MW*.48-2.0*i)/MH;v=(y-MH*.50)/MH
                d=np.hypot(.88*u+.47*v,(-.47*u+.88*v)/.62)
                strength=max(0.,min(1.,(.43-d)/.075))
                e=np.hypot(u-.12,v+.08)
                second=max(0.,min(1.,(.26-e)/.052))
                accent=abs(v+.37*u-.08)<.025 and abs(u)<.29
                row=[]
                if strength>.001:row.append(blocker(1.,4.5,(.78*strength,.21*strength,.09*strength,.45*strength)))
                if second>.001:row.append(blocker(2.,5.,(.075*second,.37*second,.85*second,.3*second)))
                if accent:row.append(blocker(.75,.75,(.86,.64,.12,.8)))
                maps_grid.append(row)
        map_path=out/f"map-{i}.exr";map_author(map_path,maps_grid,i,MW,MH,explicit_zero_rgb=bool(i))
        maps.append(map_path)
        grid=[];outside_mask=np.zeros((H,W),bool)
        for y in range(H):
            for x in range(W):
                rgb=tuple(float(v) for v in bg[y,x])
                # Explicit, externally authored light-texel subcoordinate
                # convention and discrete known receiver light-space depth.
                U=round((x*(MW-1)/(W-1))*65536)/65536
                V=round((y*(MH-1)/(H-1))*65536)/65536
                LZ=2.5+(x//24)*.125
                ids=1 if x<7 else 0
                # This is deliberately a controlled recorded light group;
                # no direct/ambient light is estimated from the photograph.
                key=tuple(float(np.float32(c*.78)) for c in rgb)
                fill=tuple(float(np.float32(c*.22)) for c in rgb)
                grid.append([camera_record(2.,2.,(1.,)*4,rgb,ids,(U,V,LZ),key,fill)])
                x0=int(U);y0=int(V);xs=[x0] if U==x0 else [x0,x0+1];ys=[y0] if V==y0 else [y0,y0+1]
                outside_mask[y,x]=ids!=0 or not any(maps_grid[a*MW+b] for a in ys for b in xs)
        receiver=out/f"receiver-{i}.exr";receiver_author(receiver,grid,i,W,H);receivers.append(receiver)
        # Native ordinary finish via explicit exact base optical projection;
        # the additional independently authored absorption-only camera plate
        # has no optical effect. Use actual original CC0 frame as backing.
        veil=out/f"veil-{i}.exr";v=[[rec(4.,4.,(0.,)*4,(0.,)*3,0)]]+[[]]*(W*H-1)
        author(veil,v,"Veil",W,H,i,True);veils.append(veil)
        back=out/f"original-back-{i}.exr";write_background(back,bg,np.ones(bg.shape[:2],np.float32),attrs=dict(kimoPlateFrame=FIRST+i));backs.append(back)
        outside.append(outside_mask)
    return frames,receivers,maps,veils,backs,outside
def race(call,receivers,maps,out,kind):
    collision=kind=="destination";is_map=kind=="map"
    label="competing-destination" if collision else ("late-original-shadow-map" if is_map else "late-original-receiver")
    source=maps[0] if is_map else receivers[0];p=out/(label+"-copy.exr");shutil.copyfile(source,p)
    rr=list(receivers);mm=list(maps)
    if is_map:mm[0]=p
    else:rr[0]=p
    raw=p.read_bytes();stamp=p.stat();dest=out/label;stop=threading.Event();acted=threading.Event();fail=[]
    def alter():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:dest.mkdir();(dest/"other-master").write_bytes(b"other studio master")
                else:
                    b=bytearray(raw);b[-1]^=1;p.write_bytes(b);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert p.stat().st_size==stamp.st_size and p.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:fail.append(str(e))
    before=call("get_project");hist=call("history_list");args=request(rr,mm,dest,W,H,MW,MH)
    t=threading.Thread(target=alter);t.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("native shadow edit published after late source/destination change")
    finally:
        stop.set();t.join()
        if not collision:p.write_bytes(raw);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not fail and sha(p)==sha(source)
    assert call("get_project")==before and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
    if collision:assert list(dest.iterdir())==[dest/"other-master"] and (dest/"other-master").read_bytes()==b"other studio master"
    else:assert not dest.exists()
    return True
def panel(path,frames,pics):
    im=Image.new("RGB",(1200,838),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a):
        v=np.clip(a[:,:,:3],0.,1.);e=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(e*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,8,"KIMO / EXTERNAL LIGHT-SPACE NATIVE DEEP SHADOW HANDOFF",15,"#82cec8")
    text(16,34,"Colored partial volume and point shadows on original recorded direct light",23)
    for y,s in [(74,"Actual CC0 original background and explicitly authored camera receiver/direct group"),(310,"Native light-space deep shadow edit, then exact native camera optical finish"),(546,"Actual original-minus-native color difference (display x 2; residual kept)")]:
        text(16,y,s,16,"#e7cd96" if y>74 else "#cddde5")
    for i,(a,b) in enumerate(zip(frames,pics,strict=True)):
        for y,v in [(94,a),(330,b),(566,np.clip((a-b[:,:,:3])*2,0,1))]:im.paste(disp(v),(16+396*i,y))
    text(16,812,"All source light coordinates and direct-light group explicitly authored; stock: Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0.",13,"#a8b9c5")
    im.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    frames,receivers,maps,veils,backs,outside=prep(stock,out)
    prior={p:sha(p) for p in [*receivers,*maps,*veils,*backs]}
    dest=out/"native-light-shadow";r=call(TOOL,**request(receivers,maps,dest,W,H,MW,MH))
    metrics,edited,actual=check(r,dest,receivers,maps)
    base=[projection(call,p,out/f"camera-base-{i}.exr") for i,p in enumerate(edited)]
    finish_dest=out/"native-camera-finish";f,pictures,finish_metrics=finish(call,base,veils,backs,finish_dest,W,H)
    outside_words=[];changed=[]
    for bg,p,mask in zip(frames,pictures,outside,strict=True):
        diff=np.any(bg.view(np.uint32)!=p[:,:,:3].view(np.uint32),axis=2)
        assert not diff[mask].any() and diff.sum()>500 and np.all(p[:,:,3]==1.)
        outside_words.append(int(mask.sum()));changed.append(int(diff.sum()))
    assert all(sha(p)==h for p,h in prior.items())
    metrics.update(stock_sha256=STOCK_SHA,license="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),
        exact_outside_original_pixels=outside_words,changed_original_pixels=changed,native_camera_finish=finish_metrics,
        late_receiver_refused=race(call,receivers,maps,out,"receiver"),late_shadow_map_refused=race(call,receivers,maps,out,"map"),
        competing_destination_preserved=race(call,receivers,maps,out,"destination"),
        native_camera_timeline_replay_words=replay(call,finish_dest/"beauty",{"package":f["package"]["manifest"]["beauty"]},pictures,out,W,H),
        scope="actual stock as controlled receiver beauty and explicitly authored additive direct group and light-space coordinates; no inferred physical lighting or scene geometry")
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipts.json").write_text(json.dumps({"shadow":r,"finish":f},indent=2))
    panel(out/"native-light-space-shadow-stock.png",frames,pictures);return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

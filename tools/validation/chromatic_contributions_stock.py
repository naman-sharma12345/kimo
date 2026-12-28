#!/usr/bin/env python3
"""SDK-authored prismatic aperture over real CC0 Mount Hood footage.
All depth, emitting objects and absorption are artist-authored (not reconstructed).
Verify every independently decoded named FLOAT and the backed ordinary picture.
"""
import argparse
import hashlib
import json
import os
import shutil
import threading
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

from chromatic_contributions_reference import (FIRST, LAYERS, ROOT, TOOL, check,
    no_rgb, read_rgb, rec, request, sha, write, write_background)
from deep_delivery_stock import MOUNTAIN_SHA
from deep_object_sequence_reference import replay

W, H = 192, 108
INDICES = (0, 3, 6)


def footage(clip):
    assert sha(clip) == MOUNTAIN_SHA, "expected the credited original CC0 WebM"
    select = "+".join(f"eq(n\\,{n})" for n in INDICES)
    data = subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(clip),
        "-an","-vf",f"select={select},scale={W}:{H}:flags=lanczos",
        "-fps_mode","passthrough","-pix_fmt","rgb48le","-f","rawvideo","-"])
    code = np.frombuffer(data,"<u2").reshape(len(INDICES),H,W,3).astype(np.float64)/65535.
    return np.where(code<=.04045,code/12.92,((code+.055)/1.055)**2.4).astype(np.float32)


def author(out, backdrop, i):
    y,x = np.mgrid[:H,:W]
    # Two counter-rotating rings share depth with a colored glass volume.
    u = (x-(W*.52+1.5*i))/H; v = (y-H*.39)/H
    phase = .32*i
    a = np.hypot(u/.98,v/1.05)
    b = np.hypot((u*.89+v*.46)/1.10,(-u*.46+v*.89)/.47)
    t = np.arctan2(v,u)
    cold = (np.exp(-((a-.215)/.010)**2) + .42*np.exp(-((a-.245)/.0045)**2))*(.66+.34*np.cos(3*t+phase)**2)
    warm = (np.exp(-((b-.269)/.012)**2) + .31*np.exp(-((b-.293)/.006)**2))*(.5+.5*np.sin(t-phase)**2)
    glass = np.clip((.248-a)/.027,0,1)*np.clip((.85+np.cos(t*2.5+phase))*.66,0,1)
    activity = (cold>.012)|(warm>.012)|(glass>.012)
    def emit(z,end,alpha,rgb,id_): return [rec(z,end,alpha,rgb,id_)]
    paths={}
    for name in LAYERS:
        grid=[]
        for yy in range(H):
            for xx in range(W):
                c,w,g=(float(arr[yy,xx]) for arr in (cold,warm,glass))
                if name=="Core" and c>.012:
                    row=emit(2.,5.,(.09*c,.33*c,.53*c,.18*c),(.09*c,.91*c,1.9*c),0)
                elif name=="Flare" and w>.012:
                    # Cross in front of the cyan arc on one side and behind on the other.
                    z=1.5 if u[yy,xx]>0 else 4.
                    row=emit(z,z+1.5,(.44*w,.18*w,.07*w,.28*w),(2.2*w,.48*w,.06*w),1)
                elif name=="Veil" and g>.012:
                    row=emit(2.5,5.5,(.71*g,.35*g,.06*g,.58*g),(0.,0.,0.),2)
                else:row=[]
                grid.append(row)
        p=out/f"{name}-{i}.exr"
        if name=="Veil":
            import tempfile
            with tempfile.TemporaryDirectory() as tmp:
                encoded=Path(tmp)/"holdout-with-zero-rgb.exr"
                write(encoded,grid,W,H,i);no_rgb(encoded,p)
        else:write(p,grid,W,H,i)
        paths[name]=p
    back=out/f"mountain-{i}.exr"
    write_background(back,backdrop,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))
    return paths,back,activity


def panel(path, originals, final, dest):
    import OpenEXR as exr
    def display(img):
        x=np.clip(img[:,:,:3],0.,1.)
        s=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255))).resize((W*2,H*2),Image.Resampling.LANCZOS)
    im=Image.new("RGB",(1200,858),"#131922")
    d=ImageDraw.Draw(im)
    def text(x,y,s,size,col="#e8ecf2"):
        d.text((x,y),s,font=ImageFont.load_default(size=size),fill=col)
    text(16,13,"KIMO   /   NATIVE DEEP CONTRIBUTIONS",15,"#7cbac4")
    text(16,38,"Prismatic aperture",30)
    text(16,79,"Original stock plate",16)
    text(16,326,"Jointly rendered picture",16,"#e9cf9b")
    text(16,575,"Absorbed red / green / blue ray fractions (utility view, not an opacity layer)",16,"#b9cad7")
    for i in range(len(final)):
        left=16+396*i
        im.paste(display(originals[i]),(left,103));im.paste(display(final[i]),(left,350))
        with exr.File(str(dest/f"frame_{FIRST+i:08}.exr"),separate_channels=True) as f:
            aa=np.stack([f.channels()["abs.Veil."+c].pixels for c in "RGB"],axis=-1)
        im.paste(display(aa),(left,599))
    text(16,828,"Mount Hood aerial footage: Pastelitodepapa, CC0. Geometry, light and glass authored separately; previews display-clipped.",14,"#9aabb4")
    im.save(path)


def prep(clip, out):
    out.mkdir(parents=True,exist_ok=False)
    frames=footage(clip)
    assert len({hashlib.sha256(a.tobytes()).hexdigest() for a in frames})==len(frames)
    jobs=[author(out,frame,i) for i,frame in enumerate(frames)]
    return frames,jobs


def late_refusal(call, rows, backs, out, collision, *, tool=TOOL, make_request=request, width=W, height=H):
    # Only mutate a private copy; the approved stock and all fixture sources
    # stay untouched. Trigger after the next frame has started writing.
    label="destination-race" if collision else "reviewed-backing-race"
    target=out/label; marker=target/"preexisting-master.txt"
    alt=list(backs)
    watched=out/(label+"-copy.exr");shutil.copyfile(backs[0],watched);alt[0]=watched
    original=watched.read_bytes();stamp=watched.stat()
    stop=threading.Event();acted=threading.Event();failures=[]
    def race():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:
                    target.mkdir();marker.write_bytes(b"independent work")
                else:
                    changed=bytearray(original);changed[-1]^=1;watched.write_bytes(changed)
                    os.utime(watched,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert watched.stat().st_size==stamp.st_size and watched.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:failures.append(str(e))
    project=call("get_project");history=call("history_list")
    args=make_request(rows,alt,target,width,height)
    worker=threading.Thread(target=race);worker.start()
    try:
        try:call(tool,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("published partial or unreviewed shot")
    finally:
        stop.set();worker.join()
        if not collision:
            watched.write_bytes(original);os.utime(watched,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not failures and not list(out.glob(".kimo-deep-delivery-*"))
    assert call("get_project")==project and call("history_list")==history and sha(watched)==sha(backs[0])
    if collision:assert list(target.iterdir())==[marker] and marker.read_bytes()==b"independent work"
    else:assert not target.exists()
    return True


def run(call,clip,out):
    frames,jobs=prep(clip,out)
    paths,backs,masks=zip(*jobs)
    originals={p:sha(p) for row in paths for p in row.values()} | {p:sha(p) for p in backs}
    dest=out/"prismatic-aperture"
    r=call(TOOL,**request(paths,backs,dest,W,H))
    metrics,images=check(r,dest,paths,backs,W,H)
    assert metrics["bit_exact_float_words"]==metrics["named_float_words"]
    changed=[]
    outside=[]
    for frame,mask,render in zip(frames,masks,images,strict=True):
        altered=np.any(render[:,:,:3].view(np.uint32)!=frame.view(np.uint32),axis=2)
        assert np.count_nonzero(altered)>W*H//32 and not altered[~mask].any()
        outside.append(int((~mask).sum()));changed.append(int(altered.sum()))
    assert all(sha(p)==h for p,h in originals.items())
    metrics.update(verified_original_stock_sha256=MOUNTAIN_SHA,
        source="Mt Hood Aerial View / Pastelitodepapa / CC0 1.0", source_frame_indices=list(INDICES),
        original_pixels_exact_outside_authored_region=outside,picture_pixels_changed=changed,
        scope="native joint visibility of two authored radiance plates and one absorption-only holdout; footage supplies no depth")
    metrics["late_same_stat_backing_rejected"]=late_refusal(call,paths,backs,out,False)
    metrics["racing_existing_destination_preserved"]=late_refusal(call,paths,backs,out,True)
    # Only the backed beauty subpackage is an ordinary scene-linear sequence.
    # Ingest, undo, redo, export and repeat from the saved native project.
    metrics["timeline_and_reloaded_rgba_words_exact"]=replay(call,dest/"beauty",
        {"package":r["package"]["manifest"]["beauty"]},images,out,W,H)
    track=call("add_track")["track_id"]
    project=call("get_project");history=call("history_list")
    try:call("ingest_verified_exr_sequence",directory=str(dest),manifest_sha256=sha(dest/"manifest.json"),track_id=track,record_start_frame=0)
    except RuntimeError as e:assert "invalid EXR sequence manifest" in str(e),e
    else:raise AssertionError("additive utility package was treated as ordinary RGBA")
    assert call("get_project")==project and call("history_list")==history
    metrics["joint_utility_refused_as_ordinary_picture"]=True
    (out/"receipt.json").write_text(json.dumps(r,indent=2))
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2))
    panel(out/"native-prismatic-aperture.png",frames,images,dest)
    return metrics


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True)
    a=p.parse_args();sys.path.insert(0,str(ROOT/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:
        print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))


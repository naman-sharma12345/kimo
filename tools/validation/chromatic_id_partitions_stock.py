#!/usr/bin/env python3
"""Artist group extraction on actual CC0 ocean footage; six separately authored
materials on three original deep plates, independently decoded and integrated.
No geometry or depth inferred from the real video backdrop.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_contributions_stock import late_refusal
from chromatic_id_partitions_reference import (ROOT, FIRST, TOOL, PLATE_TOOL,
    LABELS, LAYERS, author, check, rec, request, shot, sha, replay, write_background)
STOCK_SHA = '54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb'

W,H=192,108
INDICES=(0,3,6)


def footage(path):
    assert sha(path)==STOCK_SHA
    select="+".join(f"eq(n\\,{n})" for n in INDICES)
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-an","-vf",
        f"select={select},scale={W}:{H}:flags=lanczos","-fps_mode","passthrough","-pix_fmt","rgb48le","-f","rawvideo","-"])
    code=np.frombuffer(raw,"<u2").reshape(len(INDICES),H,W,3).astype(np.float64)/65535.
    return np.where(code<=.04045,code/12.92,((code+.055)/1.055)**2.4).astype(np.float32)


def make_frame(out,back,i):
    # Two rotating luminous ribbon families, each independently represented
    # on both original beauty plates with distinct plate-local native IDs.
    # Two optical filters are separate IDs in the absorption-only plate.
    y,x=np.mgrid[:H,:W]
    u=(x-W*.50-2.*i)/H;v=(y-H*.46)/H
    angle=np.arctan2(v,u);radius=np.hypot(u,v)
    u2=.88*u+.47*v;v2=-.47*u+.88*v
    ellipse=np.hypot(u2,v2/.51)
    a=np.minimum(1.,np.exp(-((radius-.29)/.013)**2)*(.75+.25*np.sin(5*angle+.4*i)**2))
    b=np.minimum(1.,np.exp(-((ellipse-.33)/.018)**2)*(.66+.34*np.cos(4*angle-.32*i)**2))
    c=np.minimum(1.,np.exp(-((radius-.228)/.008)**2)+.38*np.exp(-((radius-.251)/.004)**2))
    d=np.minimum(1.,np.exp(-((ellipse-.255)/.014)**2)*(.6+.4*np.sin(3*angle+.2*i)**2))
    e=np.clip((.285-radius)/.032,0,1)*np.clip((u+.035)/.09,0,1)
    f=np.clip((.285-radius)/.032,0,1)*np.clip((-u+.035)/.09,0,1)
    activity=np.maximum.reduce((a,b,c,d,e,f))>.012
    paths={}
    def bright(z,back,t,opacity,rgb,id_):
        return rec(z,back,tuple(t*v for v in opacity),tuple(t*v for v in rgb),id_)
    for name in LAYERS:
        grid=[]
        for yy in range(H):
            for xx in range(W):
                aa,bb,cc,dd,ee,ff=(float(vv[yy,xx]) for vv in (a,b,c,d,e,f))
                row=[]
                if name=="Core":
                    if aa>.012:row.append(bright(1.8,5.8,aa,(.12,.26,.58,.48),(.09,.58,1.65),0))
                    if cc>.012:row.append(bright(3.,6.,cc,(.68,.28,.09,.42),(1.85,.39,.06),1))
                elif name=="Flare":
                    z=1.2 if v[yy,xx]>0 else 4.7
                    if bb>.012:row.append(bright(z,z+1.95,bb,(.13,.24,.59,.4),(.13,.88,1.72),1))
                    if dd>.012:row.append(bright(2.2,4.3,dd,(.51,.38,.1,.37),(1.7,.46,.06),0))
                else:
                    if ee>.012:row.append(bright(2.6,6.1,ee,(.74,.42,.08,.21),(0.,0.,0.),0))
                    if ff>.012:row.append(bright(2.8,6.9,ff,(.075,.25,.68,.5),(0.,0.,0.),1))
                grid.append(row)
        path=out/f"{name}-{i}.exr";author(path,grid,name,W,H,i,name=="Veil");paths[name]=path
    bg=out/f"ocean-{i}.exr";write_background(bg,back,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))
    return paths,bg,activity


def panel(path,originals,pictures,utilities):
    im=Image.new("RGB",(1200,1065),"#121a22");draw=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d4e2ea"):draw.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(rgb):
        rgb=np.clip(rgb[:,:,:3],0,1)
        enc=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(enc*255))).resize((384,216),Image.Resampling.LANCZOS)
    def group(v,n):return np.stack([v["rad."+n+"."+c] for c in "RGB"],axis=-1)
    text(16,8,"KIMO / REVIEWED DEEP MATERIAL PARTITIONS",15,"#86cbc5")
    text(16,33,"Ocean gate   |   choose material groups across independently rendered sources",24)
    for y,label in [(74,"CC0 original footage"),(310,"Native joint beauty"),(546,"Selected 'Hero' material contribution across both plates (additive)"),(782,"Named Props + unselected emission (additive utility view)")]:
        text(16,y,label,16,"#e8cc91" if y>74 else "#cadce6")
    for i,(bg,beauty,v) in enumerate(zip(originals,pictures,utilities,strict=True)):
        left=16+396*i
        for y,img in [(94,bg),(330,beauty),(566,group(v,"Hero")),(802,group(v,"Props")+group(v,"other"))]:
            im.paste(disp(img),(left,y))
    text(16,1038,"Actual Kimo FLOAT outputs. Operator-authored depth and material IDs; Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0.",13,"#adbdc6")
    im.save(path)


def run(call, clip, out):
    out.mkdir(parents=True,exist_ok=False)
    frames=footage(clip)
    assert len({hashlib.sha256(a.tobytes()).hexdigest() for a in frames})==len(frames)
    paths,backs,masks=zip(*(make_frame(out,v,i) for i,v in enumerate(frames)))
    reviewed={p:sha(p) for row in paths for p in row.values()}|{p:sha(p) for p in backs}
    whole=out/"plate-baseline";call(PLATE_TOOL,**shot(paths,backs,whole,W,H))
    dest=out/"joint-materials";r=call(TOOL,**request(paths,backs,dest,W,H))
    metrics,pictures,utilities=check(r,dest,paths,backs,W,H,whole)
    metrics["outside_pixel_identity"]=[]
    metrics["selected_hero_pixels"]=[]
    metrics["nonhero_only_pixels"]=[]
    for bg,pic,mask,v in zip(frames,pictures,masks,utilities,strict=True):
        diff=np.any(bg.view(np.uint32)!=pic[:,:,:3].view(np.uint32),axis=2)
        assert not np.any(diff[~mask]) and np.count_nonzero(diff)>1000
        hero=np.any(np.stack([v["rad.Hero."+c] for c in "RGB"],axis=0)!=0,axis=0)
        other=np.any(np.stack([v["rad.other."+c]+v["rad.Props."+c] for c in "RGB"],axis=0)!=0,axis=0)
        assert hero.sum()>300 and (other&~hero).sum()>100
        metrics["outside_pixel_identity"].append(int((~mask).sum()))
        metrics["selected_hero_pixels"].append(int(hero.sum()));metrics["nonhero_only_pixels"].append(int((other&~hero).sum()))
    assert all(sha(p)==h for p,h in reviewed.items())
    metrics["late_same_stat_backing_rejected"]=late_refusal(call,paths,backs,out,False,tool=TOOL,make_request=request,width=W,height=H)
    metrics["racing_existing_destination_preserved"]=late_refusal(call,paths,backs,out,True,tool=TOOL,make_request=request,width=W,height=H)
    metrics["exact_timeline_replay_words"]=replay(call,dest/"beauty",{"package":r["package"]["manifest"]["beauty"]},pictures,out,W,H)
    track=call("add_track")["track_id"];project=call("get_project");history=call("history_list")
    try:call("ingest_verified_exr_sequence",directory=str(dest),manifest_sha256=sha(dest/"manifest.json"),track_id=track,record_start_frame=0)
    except RuntimeError as e:assert "invalid EXR sequence manifest" in str(e),e
    else:raise AssertionError("incorrect ordinary picture import")
    assert call("get_project")==project and call("history_list")==history
    metrics.update(stock_sha256=STOCK_SHA,license="bellergy / Aerial Shot Of Sea With Speedboat / CC0 1.0",source_frame_indices=list(INDICES),
        scope="three authored original plates, each with two or more material identities; no inferred geometry or new light transport")
    (out/"receipt.json").write_text(json.dumps(r,indent=2));(out/"evidence.json").write_text(json.dumps(metrics,indent=2))
    panel(out/"native-joint-material-partitions.png",frames,pictures,utilities)
    return metrics

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

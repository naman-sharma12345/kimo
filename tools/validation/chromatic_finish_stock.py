#!/usr/bin/env python3
"""Actual CC0 stock + independently authored overlapping glass/deep optical
elements -> native chromatic transport -> opaque verified sequence -> exact
pinned editorial timeline replay. No vendor comparison or captured depth.

Usage: chromatic_finish_stock.py KIMO_MCP CLEAN_RGB16_MKV NEW_DIR
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

import numpy as np
import OpenEXR as exr

from chromatic_finish_reference import (
    COLOR,PROFILE,FIRST,RATE,entry,request,oracle,read_chromatic,read_beauty,raw_sha,
    verify_package,write_background,sha,
)
from deep_chromatic_stock import filters
from deep_paired_stock import W,H,STOCK_SHA
from chromatic_stack_reference import MODEL,POINTS
from chromatic_deep_merge import ASSOCIATION

ROOT=Path(__file__).resolve().parents[2]
FPS=24000/1001
RECORD=7
NAMES=("A","AB","AG","AR","B","G","R","Z","ZBack")

def stocks(path):
    assert sha(path)==STOCK_SHA
    # Select four actual distinct stock image frames. The exact 24000/1001
    # clock below is the authored VFX shot-frame assignment, not a claim the
    # CC0 original was recorded at that cadence.
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-an",
      "-vf","select=eq(n\\,0)+eq(n\\,2)+eq(n\\,4)+eq(n\\,6)","-fps_mode","passthrough",
      "-pix_fmt","rgb48le","-f","rawvideo","-"])
    code=np.frombuffer(raw,dtype="<u2").reshape(4,H,W,3).astype(np.float64)/65535.
    linear=np.where(code<=.04045,code/12.92,((code+.055)/1.055)**2.4).astype(np.float32)
    assert len({hashlib.sha256(x.tobytes()).hexdigest() for x in linear})==4
    return linear
def one_deep(path,color,alpha,mask,z,back):
    arrays={n:np.empty((H,W),object) for n in NAMES}
    for y in range(H):
        for x in range(W):
            if not mask[y,x]:
                for n in NAMES:arrays[n][y,x]=None
                continue
            v=dict(zip(("A","AR","AG","AB"),alpha[y,x]));v.update(zip("RGB",color[y,x]))
            v.update(Z=z,ZBack=back)
            for n in NAMES:arrays[n][y,x]=np.array([v[n]],np.float32)
    attrs=dict(COLOR,type=exr.deepscanline,compression=exr.ZIPS_COMPRESSION,
        kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated")
    exr.File(attrs,{n:exr.Channel(n,a,1,1,n.startswith("A")) for n,a in arrays.items()}).write(str(path))
def optical_inputs(frame,out,src):
    yy,xx=np.mgrid[:H,:W]+.5
    volumes=filters()
    foreground=[];count=0
    # Each pane is independently authored in physical depth [1,4]/[2,5].
    for i,(_,_,c,a,mask) in enumerate(volumes):
        path=out/f"glass-{frame}-{i}.exr"
        one_deep(path,c,a,mask,1.+i,4.+i);foreground.append(path);count+=int(mask.sum())
    overlap=volumes[0][4]&volumes[1][4]
    center=82.+.12*(xx-171.)+5.*np.sin((xx-165.)*.07+frame*.5)
    emit=np.exp(-np.square((yy-center)/2.3))*np.clip(1.-np.square((xx-171.)/60.),0,1)
    emit=np.where(overlap,emit,0)
    alpha=(emit[...,None]*np.array([.19,.10,.25,.36])).astype(np.float32)
    color=(emit[...,None]*np.array([.77,.33,.06])).astype(np.float32)
    mask=overlap&(emit>1e-6);path=out/f"inner-{frame}.exr"
    one_deep(path,color,alpha,mask,3.,3.);foreground.append(path);count+=int(mask.sum())
    stock=out/f"deep-background-{frame}.exr"
    one_deep(stock,src,np.ones((H,W,4),np.float32),np.ones((H,W),bool),6.,6.)
    return foreground,stock,count
def transparent_rejected(k,folder,src,track):
    folder.mkdir()
    path=folder/f"frame_{FIRST:08}.exr";shutil.copyfile(src,path)
    m=dict(schema="kimo.verified-exr-sequence.1",width=W,height=H,first_frame=FIRST,rate=RATE,
        transfer="scene_linear",gamut=0,reference_white_nits=100.,alpha="straight",storage="float32",
        frames=[dict(frame=FIRST,file=path.name,bytes=path.stat().st_size,sha256=sha(path))])
    (folder/"manifest.json").write_text(json.dumps(m,indent=2))
    before=k.call("get_project")
    try:k.call("ingest_verified_exr_sequence",directory=str(folder),manifest_sha256=sha(folder/"manifest.json"),track_id=track,record_start_frame=RECORD)
    except RuntimeError as e:
        assert "EXR" in str(e) or "chromatic" in str(e),e
    else:raise AssertionError("tagged component-opacity source was silently imported as ordinary beauty")
    assert k.call("get_project")==before
def panel(path,src,actual,metrics):
    from PIL import Image,ImageDraw,ImageFont
    def disp(a):
        a=np.clip(a,0,1);a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(255*a))).resize((320,180))
    im=Image.new("RGB",(1344,536),"#101722");d=ImageDraw.Draw(im)
    def label(x,y,text,size=17,color="#e9f0f1"):
        d.text((x,y),text,font=ImageFont.load_default(size=size),fill=color)
    label(20,14,"KIMO / VERIFIED CHROMATIC-TO-EDITORIAL SHOT",16,"#9ed7dc")
    label(20,41,"Finish real deep colored transmission, then replay the exact opaque picture on the timeline.",24)
    for j,(row,kind) in enumerate([(src,"CC0 CAMERA PLATE"),(actual,"NATIVE EDITORIAL REPLAY")]):
        for i,v in enumerate(row):
            x=20+i*330;y=93+j*210;label(x,y,f"{kind} / #{i+1}",14,"#f7cb91")
            im.paste(disp(v[:,:,:3]),(x,y+23))
    label(20,515,f"{metrics['timeline_exact_RGBA_words']:,} native replay words exact at 24000/1001; {metrics['verified_pinned_frames']} pinned files.",16,"#b1d5d2")
    im.save(path)
def run(engine,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    source=stocks(stock)
    inputs=out/"authored";inputs.mkdir()
    rows=[];expected=[];foreground_paths=[];direct=[];input_sha={};counts=0
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(str(engine),timeout=120) as k:
        for i,rgb in enumerate(source):
            fg,deep_bg,n=optical_inputs(i,inputs,rgb);counts+=n+W*H
            for p in fg+[deep_bg]:input_sha[p]=sha(p)
            def flatten(paths,target):
                r=k.call("flatten_deep_chromatic_stack",plates=[dict(source_path=str(p),sha256=sha(p)) for p in paths],
                    path=str(target),association=ASSOCIATION,overlap_model=MODEL,coincident_points=POINTS)
                assert r["sha256"]==sha(target);return r["source_samples"]
            foreground=inputs/f"native-foreground-{i}.exr"
            assert flatten(fg,foreground)==n
            foreground_paths.append(foreground);input_sha[foreground]=sha(foreground)
            joint=inputs/f"native-one-pass-{i}.exr";assert flatten(fg+[deep_bg],joint)==n+W*H
            input_sha[joint]=sha(joint)
            # Alternate unresolved chromatic source + reviewed ordinary
            # backdrop, and one already fully opaque source mode.
            ordinary=inputs/f"ordinary-bg-{i}.exr"
            alpha=None if i%2==0 else np.ones((H,W),np.float32)
            write_background(ordinary,rgb,alpha,compression=exr.ZIP_COMPRESSION if i%2==0 else exr.PIZ_COMPRESSION,
                tiled=i%2==1,attrs=dict(kimoPlateFrame=FIRST+i,kimoPlateRateNum=24000,kimoPlateRateDen=1001))
            input_sha[ordinary]=sha(ordinary)
            direct.append(oracle(read_chromatic(joint),None))
            if i==3:
                rows.append(entry(FIRST+i,joint));expected.append(direct[-1])
            else:
                rows.append(entry(FIRST+i,foreground,ordinary))
                expected.append(oracle(read_chromatic(foreground),rgb))
        target=out/"finished"
        receipt=k.call("finish_chromatic_exr_sequence",**request(target,rows,W,H))
        manifest=verify_package(receipt,target,expected)
        max_intermediate=max(float(np.max(np.abs(a-b))) for a,b in zip(expected,direct))
        assert max_intermediate<3e-7
        k.call("new_project",width=W,height=H,fps=FPS,render_quality="current")
        k.call("set_color_pipeline",settings=dict(enabled=True,working_gamut=0,input_gamut=0,input_transfer=1))
        track=k.call("add_track")["track_id"]
        transparent_rejected(k,out/"unresolved_reject",foreground_paths[0],track)
        q=dict(directory=str(target),manifest_sha256=receipt["package"]["manifest_sha256"],track_id=track,record_start_frame=RECORD)
        before=k.call("get_project")
        planned=k.call("ingest_verified_exr_sequence",**q,dry_run=True);assert before==k.call("get_project")
        data=k.call("ingest_verified_exr_sequence",**q)
        assert planned["frames"]==data["frames"]
        for i,row in enumerate(data["frames"]):
            assert row["record_frame"]==RECORD+i and row["source_frame"]==FIRST+i
            assert row["decoded_straight_rgba_f32le_sha256"]==raw_sha(expected[i])
        saved=out/"finished-review.kimo";k.call("save_project",path=str(saved))
    with Kimo(str(engine),timeout=120) as k:
        k.call("load_project",path=str(saved))
        verification=k.call("verify_original_media",asset_ids=[row["asset_id"] for row in data["frames"]])
        assert verification["verified"]==len(rows) and verification["changed"]==0 and verification["offline_or_unreadable"]==0
        for row,item in zip(data["frames"],verification["items"]):
            assert row["asset_id"]==item["asset_id"] and row["original_sha256"]==item["sha256"]
        replay=out/"timeline-replay"
        k.call("export_scene_linear_exr_sequence",dest_dir=str(replay),start_frame=RECORD,frame_count=len(rows),alpha_mode="associated")
        actual=[]
        # Opaque A1 means associated and straight RGB are identical. Inspect
        # actual replay EXRs directly with independent SDK, not preview bytes.
        for i,want in enumerate(expected):
            path=replay/f"frame_{RECORD+i:08}.exr"
            with exr.File(str(path),separate_channels=True) as f:
                assert f.header()["kimoAlphaMode"]=="associated"
                got=np.stack([f.channels()[n].pixels for n in "RGBA"],axis=2)
            assert np.array_equal(got.view(np.uint32),want.view(np.uint32))
            actual.append(got)
    assert all(sha(p)==v for p,v in input_sha.items())
    assert all(sha(target/row["file"])==row["sha256"] for row in manifest["frames"])
    metrics=dict(sdk=exr.__version__,stock_sha256=STOCK_SHA,authored_source_frames=len(rows),original_deep_records_per_joint_total=counts,
        finished_RGBA_words_exact=len(rows)*W*H*4,timeline_exact_RGBA_words=len(rows)*W*H*4,
        max_abs_intermediate_FLOAT_vs_one_pass_deep=max_intermediate,verified_pinned_frames=verification["verified"],
        rational_rate="24000/1001",manifest_sha256=receipt["package"]["manifest_sha256"],
        original_source_hashes_unchanged=True,tagged_unresolved_rejected_without_project_mutation=True,
        source="CC0 bellergy stock; authored glass volumes and emitting sheet; no inferred depth or vendor comparison")
    panel(out/"chromatic-finish-editorial-stock.png",source,actual,metrics)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2))
    return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("engine",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path)
    a=p.parse_args();print(json.dumps(run(a.engine.resolve(),a.stock.resolve(),a.out.resolve()),indent=2))

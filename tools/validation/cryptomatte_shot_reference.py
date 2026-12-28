#!/usr/bin/env python3
"""Author actual reviewed multi-frame standard Cryptomatte with OpenEXR SDK,
then independently verify exact ranked ID coverage through native Kimo shot
turnover, real editable timeline, save/reload and transactional refusals.
--generate DIRECTORY writes independent files; --mcp EXE --out NEW_DIRECTORY
runs the actual engine. No SDK is required by native Kimo.
"""
import argparse
import copy
import hashlib
from fractions import Fraction
import json
import os
from pathlib import Path
import shutil
import sys
import numpy as np
import OpenEXR as exr
from flat_exr_cryptomatte_proof import murmur,crypto_bits
ROOT=Path(__file__).resolve().parents[2]
FIXTURES=ROOT/"crates/kimo-core/tests/fixtures/crypto_shot"
W,H=32,24
FIRST=1001;RECORD=7;RATE=dict(num=24000,den=1001);FPS=RATE['num']/RATE['den']
LAYER="CryptoObject";NAMES=["ship,hero","edge_298","glass"];SELECT=NAMES[:2]
BITS={n:crypto_bits(n) for n in NAMES};assert BITS=={"ship,hero":0x81ef6241,"edge_298":0x80d0c467,"glass":0xc17feb92}
assert murmur("edge_298")==0x8050c467
KEY=f"{crypto_bits(LAYER):08x}"[:7]
COLOR=dict(colorInteropID="lin_rec709_scene",chromaticities=(.64,.33,.30,.60,.15,.06,.3127,.329),whiteLuminance=100.,kimoAlphaMode="straight")

def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def raw_sha(a):return hashlib.sha256(np.asarray(a,dtype="<f4").tobytes()).hexdigest()
def fbits(ids):return np.asarray(ids,dtype=np.uint32).view(np.float32)
def rank_header(tile=False,names=NAMES,**extra):
    h={"type":exr.tiledimage if tile else exr.scanlineimage,"compression":exr.PIZ_COMPRESSION if tile else exr.ZIP_COMPRESSION,
        "colorInteropID":"data",f"cryptomatte/{KEY}/name":LAYER,f"cryptomatte/{KEY}/hash":"MurmurHash3_32",
        f"cryptomatte/{KEY}/conversion":"uint32_to_float32",f"cryptomatte/{KEY}/manifest":json.dumps({n:f"{crypto_bits(n):08x}" for n in names},separators=(",",":"))}
    if tile:
        t=exr.TileDescription();t.xSize=11;t.ySize=7;t.mode=exr.ONE_LEVEL;t.roundingMode=exr.ROUND_DOWN;h["tiles"]=t
    h.update(extra);return h

def source_fixture(i,w=W,h=H):
    y,x=np.mgrid[:h,:w]
    a=np.array([0.,.25,.5,1.],np.float32)[(x+y+i)%4]
    rgb=np.stack([1.+(x%4)*.25+i*.125,-.5+(y%5)*.25,((x+y)%9)*.125],axis=-1).astype(np.float32)
    # Frame 3 retains names in manifest, but selected IDs are absent in all
    # ranked contributions; valid exact zero coverage, no phantom match.
    hero=((x+2*i)%9<4)&(i!=3);edge=((y+i)%7<3)&(i!=3)
    wh=np.where(hero,a*.375,0.);we=np.where(edge,a*.125,0.);wg=a*.875-wh-we
    # Real ranked unique object IDs, descending absolute coverage; when all
    # three contribute the selected edge is present in the second rank set.
    weights=np.stack([wh,we,wg],axis=-1).astype(np.float32)
    order=np.argsort(-weights,axis=-1,kind="stable")
    ww=np.take_along_axis(weights,order,axis=-1)
    ii=np.asarray([BITS[n] for n in NAMES],np.uint32)[order]
    ii=np.where(ww>0,ii,0).astype(np.uint32)
    raw={};zero=np.zeros((h,w),np.float32)
    for k,rank in enumerate([(fbits(ii[:,:,0]),ww[:,:,0],fbits(ii[:,:,1]),ww[:,:,1]),(fbits(ii[:,:,2]),ww[:,:,2],zero,zero)]):
        for n,v in zip("RGBA",rank):raw[f"{LAYER}{k:02d}.{n}"]=np.asarray(v,np.float32)
    return np.dstack((rgb,a)),raw

def write_beauty(path,rgba,associated=False,**extra):
    pix=rgba.copy()
    if associated:pix[:,:,:3]*=pix[:,:,3:]
    h=dict(COLOR,type=exr.scanlineimage,compression=exr.ZIP_COMPRESSION,kimoAlphaMode="associated" if associated else "straight")
    h.update(extra)
    exr.File(h,{n:pix[:,:,i].copy() for i,n in enumerate("RGBA")}).write(str(path))

def write_ranks(path,raw,i,names=NAMES,**extra):
    exr.File(rank_header(i%2==1,names,**extra),{n:np.ascontiguousarray(a) for n,a in raw.items()}).write(str(path))

# Input manifest's frame list is the pairing clock; optional beauty header
# rate/frame metadata may agree, but cannot independently change this clock.
# Rank header timing markers remain unsupported.
def write_pair_manifests(root,w,h,count=4,associated=False):
    beauty=[dict(frame=n,file=f"frame_{n:08}.exr",bytes=(root/f"frame_{n:08}.exr").stat().st_size,sha256=sha(root/f"frame_{n:08}.exr")) for n in range(FIRST,FIRST+count)]
    m=dict(schema="kimo.verified-exr-sequence.1",width=w,height=h,first_frame=FIRST,rate=RATE,transfer="scene_linear",gamut=0,reference_white_nits=100.,alpha="associated" if associated else "straight",storage="float32",frames=beauty)
    (root/"manifest.json").write_text(json.dumps(m,sort_keys=True,separators=(",",":")))
    crypto=[dict(frame=row["frame"],beauty_sha256=row["sha256"],file=f"crypto_{row['frame']:08}.exr",bytes=(root/f"crypto_{row['frame']:08}.exr").stat().st_size,sha256=sha(root/f"crypto_{row['frame']:08}.exr")) for row in beauty]
    c=dict(schema="kimo.verified-cryptomatte-sequence.1",beauty_manifest_sha256=sha(root/"manifest.json"),width=w,height=h,first_frame=FIRST,rate=RATE,part_index=0,layer=LAYER,frames=crypto)
    (root/"cryptomatte.json").write_text(json.dumps(c,sort_keys=True,separators=(",",":")))
    return m,c

def generate(root):
    root.mkdir(parents=True,exist_ok=True)
    for i in range(4):
        b,a=source_fixture(i);n=FIRST+i
        tags = {}
        if i == 1: tags = dict(kimoPlateFrame=n,kimoPlateRateNum=24000,kimoPlateRateDen=1001)
        if i == 2: tags = dict(framesPerSecond=Fraction(24000,1001))
        write_beauty(root/f"frame_{n:08}.exr",b,**tags);write_ranks(root/f"crypto_{n:08}.exr",a,i)
    return write_pair_manifests(root,W,H)

def read_rgba(path):
    with exr.File(str(path),separate_channels=True) as f:return np.stack([f.channels()[n].pixels for n in "RGBA"],axis=2)
def read(r):
    with exr.File(str(r),separate_channels=True) as f:return {n:c.pixels.copy() for n,c in f.channels().items()}
def oracle(root,selection=SELECT):
    m=json.loads((root/"manifest.json").read_text());c=json.loads((root/"cryptomatte.json").read_text());expect=[]
    selected={crypto_bits(n) for n in selection}
    for b,a in zip(m["frames"],c["frames"]):
        bp=root/b["file"];ap=root/a["file"]
        assert sha(bp)==b["sha256"]==a["beauty_sha256"] and sha(ap)==a["sha256"]
        beauty=read_rgba(bp)
        if m["alpha"]=="associated":
            alpha=beauty[:,:,3:].copy();np.divide(beauty[:,:,:3],alpha,out=beauty[:,:,:3],where=alpha!=0)
        raw=read(ap);cov=np.zeros(beauty.shape[:2],np.float64)
        for i in range(len(raw)//4):
            for n,w in [("R","G"),("B","A")]:
                ids=raw[f"{LAYER}{i:02d}.{n}"].view(np.uint32);weights=raw[f"{LAYER}{i:02d}.{w}"]
                cov+=np.where(np.isin(ids,list(selected)),weights,0.)
        assert np.all(cov<=beauty[:,:,3]);cov=cov.astype(np.float32)
        matte=np.stack([cov,cov,cov,np.ones_like(cov)],axis=2)
        cutout=np.dstack((np.where(cov[:,:,None]!=0,beauty[:,:,:3]*cov[:,:,None],0.),cov))
        expect.append((beauty,cov,matte,cutout))
    return expect

def args(root,track,mode,dry=False,selection=SELECT):
    return dict(directory=str(root),manifest_sha256=sha(root/"manifest.json"),cryptomatte_manifest_sha256=sha(root/"cryptomatte.json"),track_id=track,record_start_frame=RECORD,selection=selection,mode=mode,dry_run=dry)
def setup(call,w,h):
    call("new_project",width=w,height=h,fps=FPS,render_quality="current")
    call("set_color_pipeline",settings=dict(enabled=True,working_gamut=0,input_gamut=0,input_transfer=0,tone_map=False,gamut_compress=False))
    return call("add_track")["track_id"]
def export_and_check(call,out,expect,mode):
    call("export_scene_linear_exr_sequence",dest_dir=str(out),start_frame=RECORD,frame_count=len(expect),alpha_mode="associated")
    count=0
    for i,row in enumerate(expect):
        actual=read_rgba(out/f"frame_{RECORD+i:08}.exr");want=row[2 if mode=="matte" else 3]
        # Color math uses native associated float values; no display LUT.
        assert actual.shape==want.shape and np.array_equal(actual.view(np.uint32),want.view(np.uint32)),(mode,i,float(np.max(abs(actual-want))))
        count+=actual.size
    return count

def run_positive(call,root,out,mode,w=W,h=H,history=True):
    root=root.resolve();expect=oracle(root);track=setup(call,w,h)
    q=args(root,track,mode,True);before=call("get_project");hist=call("history_list")
    plan=call("ingest_verified_cryptomatte_sequence",**q);assert call("get_project")==before and call("history_list")==hist and plan["dry_run"]
    q["dry_run"]=False;r=call("ingest_verified_cryptomatte_sequence",**q)
    assert r["frames"]==plan["frames"] and r["inline_manifest_name_to_ID"]==BITS and r["stable_inline_manifest"]
    for i,(row,p) in enumerate(zip(r["frames"],expect)):
        assert row["source_frame"]==FIRST+i and row["record_frame"]==RECORD+i
        assert row["decoded_straight_rgba_f32le_sha256"]==raw_sha(p[0]) and row["selected_coverage_f32le_sha256"]==raw_sha(p[1])
    after=call("get_project")
    if history:
        call("undo");assert call("get_project")==before
        call("redo");assert call("get_project")==after
    words=export_and_check(call,out/f"{mode}-native",expect,mode)
    saved=out/f"{mode}.kimo";call("save_project",path=str(saved));payload=json.loads(saved.read_text());assert payload['kimo']['schema_version']==25
    if history:
        weakened=out/f"{mode}-weakened.kimo";payload['kimo']['schema_version']=24;weakened.write_text(json.dumps(payload));current=call("get_project")
        try:call("load_project",path=str(weakened))
        except RuntimeError:assert call("get_project")==current
        else:raise AssertionError("older schema admitted new verified shot binding")
    call("load_project",path=str(saved));words+=export_and_check(call,out/f"{mode}-reloaded",expect,mode)
    return words,r,track,expect

def run(call,out,fixtures=FIXTURES):
    out.mkdir(parents=True,exist_ok=False);root=out/"shot";shutil.copytree(fixtures,root)
    original={p:sha(p) for p in root.iterdir()}
    # Verify both matte and cutout through native editable timeline paths.
    total=0;data={}
    for mode in ("matte","cutout"):
        n,r,track,expect=run_positive(call,root,out,mode);total+=n;data[mode]=r
    assert np.count_nonzero(expect[-1][1])==0
    before=call("get_project");hist=call("history_list")
    # Warm actual current shot's last-frame sidecar, then alter a single byte
    # at the identical path/size/mtime. Reusing previously decoded cache must
    # refuse rather than treat the stamp as full content identity.
    final=out/"warm-one";call("export_scene_linear_exr_sequence",dest_dir=str(final),start_frame=RECORD+3,frame_count=1,alpha_mode="associated")
    x=root/f"crypto_{FIRST+3:08}.exr";b=x.read_bytes();st=x.stat();changed=bytearray(b);changed[-1]^=1;x.write_bytes(changed);os.utime(x,ns=(st.st_atime_ns,st.st_mtime_ns));assert x.stat().st_mtime_ns==st.st_mtime_ns
    bad_dir=out/"warm-refused"
    try:call("export_scene_linear_exr_sequence",dest_dir=str(bad_dir),start_frame=RECORD+3,frame_count=1,alpha_mode="associated")
    except RuntimeError as e:assert "changed" in str(e) or "SHA256" in str(e);assert not bad_dir.exists()
    else:raise AssertionError("same-stat warm Cryptomatte decoy accepted")
    x.write_bytes(b);os.utime(x,ns=(st.st_atime_ns,st.st_mtime_ns));assert sha(x)==original[x]
    assert call("get_project")==before and call("history_list")==hist
    # Independent valid paired-file fixtures allowing late semantic faults,
    # not merely a wrong package hash. All refusal paths preserve project,
    # source identity and history after validation of preceding frames.
    track=setup(call,W,H);before=call("get_project");hist=call("history_list");neg=[]
    for fault in ("wrong-pair-digest","bad-rational","map-change","unknown-id","coverage","frame-tag","camera-marker","wrong-color","extra-channel","rank-neutral","rank-rendering","rank-look","beauty-clock","beauty-rate","truncated","swapped","linked"):
        dst=out/f"fault-{fault}";shutil.copytree(root,dst);last=dst/f"crypto_{FIRST+3:08}.exr"
        if fault in ("wrong-pair-digest","bad-rational"):
            q=json.loads((dst/"cryptomatte.json").read_text());
            if fault=="wrong-pair-digest":q["frames"][-1]["beauty_sha256"]=q["frames"][0]["beauty_sha256"]
            else:q["rate"]=dict(num=48000,den=2002)
            (dst/"cryptomatte.json").write_text(json.dumps(q))
        elif fault=="swapped":shutil.copyfile(dst/f"crypto_{FIRST:08}.exr",last)
        elif fault=="linked":
            last.unlink()
            try:last.symlink_to(x)
            except OSError as e:
                if os.name!="nt" or getattr(e,"winerror",None)!=1314:raise
                continue
        else:
            beauty,raw=source_fixture(3)
            if fault=="beauty-clock":write_beauty(dst/f"frame_{FIRST+3:08}.exr",beauty,kimoPlateFrame=FIRST)
            elif fault=="beauty-rate":write_beauty(dst/f"frame_{FIRST+3:08}.exr",beauty,framesPerSecond=Fraction(24,1))
            elif fault=="rank-neutral":write_ranks(last,raw,3,adoptedNeutral=np.array([.3127,.329],np.float32))
            elif fault=="rank-rendering":write_ranks(last,raw,3,renderingTransform="alternate-render-transform")
            elif fault=="rank-look":write_ranks(last,raw,3,lookModTransform="alternate-look-transform")
            elif fault=="map-change":write_ranks(last,raw,3,names=NAMES+["new-object"])
            elif fault=="unknown-id":raw[f"{LAYER}00.R"][0,2]=fbits(0x12345678);write_ranks(last,raw,3)
            elif fault=="coverage":raw[f"{LAYER}00.G"][0,1]=1.;write_ranks(last,raw,3)
            elif fault=="frame-tag":write_ranks(last,raw,3,kimoPlateFrame=1000)
            elif fault=="camera-marker":write_ranks(last,raw,3,horizontalFieldOfView=70.)
            elif fault=="wrong-color":write_ranks(last,raw,3,colorInteropID="lin_rec709_scene")
            elif fault=="extra-channel":raw["unknown.R"]=np.zeros((H,W),np.float32);write_ranks(last,raw,3)
            elif fault=="truncated":last.write_bytes(last.read_bytes()[:-17])
            write_pair_manifests(dst,W,H)
        neg.append((fault,args(dst,track,"matte")))
    for label,q in neg+[("missing-selected-name",args(root,track,"matte",False,["nope"])),("invalid-mode",args(root,track,"guess"))]:
        try:call("ingest_verified_cryptomatte_sequence",**q)
        except RuntimeError as e:
            neg_error=str(e);assert call("get_project")==before and call("history_list")==hist
            if label in {"frame-tag","camera-marker","wrong-color","extra-channel","rank-neutral","rank-rendering","rank-look"}:assert "metadata" in neg_error or "rank-only" in neg_error or "semantics" in neg_error,(label,neg_error)
            if label=="beauty-clock":assert "frame/clock marker" in neg_error,(label,neg_error)
            if label=="beauty-rate":assert "unambiguous flat single-view registration" in neg_error,(label,neg_error)
        else:raise AssertionError(f"unexpected admitted {label}")
    assert all(sha(p)==v for p,v in original.items())
    evidence=dict(sdk=exr.__version__,frames=4,rational_rate="24000/1001",selected_names=SELECT,stable_inline_manifest=BITS,
        native_timeline_RGBA_words_exact=total,source_rank_sets=2,source_and_prior_unchanged=True,dry_run_undo_redo_and_reload_exact=True,
        same_stat_warm_cache_refused=True,exact_beauty_clock_markers_admitted=True,rank_color_transform_metadata_refused=True,atomic_negative_transactions=len(neg)+2,zero_coverage_object_absence_frame=True,profile="reviewed external authored rank data, not inferred segmentation")
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));(out/"native-receipts.json").write_text(json.dumps(data,indent=2));return evidence
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

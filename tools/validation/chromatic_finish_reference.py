#!/usr/bin/env python3
"""Official OpenEXR SDK opaque chromatic finishing package proof.

sdk-authored FLOAT component planes and standard lossless RGB(A) background
fixtures. Verify actual native ordinary RGBA output words, exact color and
rational sequence manifest, pinned source/provenance and transactional faults.
Use chromatic_finish_stock.py for end-to-end native timeline replay.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import numpy as np
import OpenEXR as exr

ROOT=Path(__file__).resolve().parents[2]
FIXTURES=ROOT/"crates/kimo-core/tests/fixtures/deep"
PROFILE="component_associated_scene_linear_v1"
COLOR={"colorInteropID":"lin_rec709_scene","ocioColorSpace":"Linear Rec.709",
       "chromaticities":(.64,.33,.30,.60,.15,.06,.3127,.329),
       "whiteLuminance":100.,"adoptedNeutral":np.array([.3127,.329],np.float32)}
W,H=18,16
FIRST=1001
RATE=dict(num=24000,den=1001)
NAMES=("A","AB","AG","AR","B","G","R")
# R,G,B,A,AR,AG,AB: clear, fractional, fully opaque RGB independent
# general alpha, signed zero, zero-component-alpha emission, signed HDR.
ROWS=[
    [0.,0.,0.,0.,0.,0.,0.],
    [.125,-.25,1.75,.5,.25,.5,.75],
    [-0.,2.,-1.,0.,1.,1.,1.],
    [0.,-0.,.5,1.,0.,1.,0.],
    [-1.,.25,0.,.25,.75,0.,.5],
    [2.,.125,.5,.75,0.,.125,1.],
]
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def h(flat=True,compression=exr.NO_COMPRESSION):
    return dict(COLOR,type=exr.scanlineimage if flat else exr.tiledimage,compression=compression)
def write_chromatic(path,values,attrs=None):
    header=dict(h(),kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated")
    if attrs:header.update(attrs)
    exr.File(header,{n:exr.Channel(n,np.ascontiguousarray(values[n],np.float32),1,1,n.startswith("A"))
                    for n in values}).write(str(path))
def write_background(path,rgb,alpha=None,compression=exr.ZIP_COMPRESSION,tiled=False,attrs=None):
    header=h(not tiled,compression)
    if alpha is not None:header["kimoAlphaMode"]="straight"
    if tiled:
        tile=exr.TileDescription();tile.xSize=4;tile.ySize=2;tile.mode=exr.ONE_LEVEL
        header["tiles"]=tile
    if attrs:header.update(attrs)
    c={n:np.ascontiguousarray(rgb[:,:,i],np.float32) for i,n in enumerate("RGB")}
    if alpha is not None:c["A"]=np.ascontiguousarray(alpha,np.float32)
    exr.File(header,c).write(str(path))
def source_arrays():
    a=np.array(ROWS,np.float32);a=np.tile(np.stack((a,a[::-1])),(H//2,W//6,1))
    return {n:a[:,:,i].copy() for i,n in enumerate(("R","G","B","A","AR","AG","AB"))}
def bg_arrays():
    yy,xx=np.mgrid[:H,:W]
    b=np.stack((.5+xx*.125,-.5+yy*.25+xx*.125,2.+(xx+yy)*.25),axis=2).astype(np.float32)
    b[0,0]=np.array([-0.,-0.,.5],np.float32)
    b[1,5]=np.array([.25,-0.,-0.],np.float32)
    return b
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    v=source_arrays();write_chromatic(folder/"chromatic_finish_translucent.exr",v)
    opaque={n:(np.ones((H,W),np.float32) if n.startswith("A") else x.copy()) for n,x in v.items()}
    write_chromatic(folder/"chromatic_finish_opaque.exr",opaque)
    b=bg_arrays()
    write_background(folder/"chromatic_finish_bg_rgb.exr",b,compression=exr.ZIP_COMPRESSION)
    write_background(folder/"chromatic_finish_bg_rgba.exr",b*2,np.ones((H,W),np.float32),compression=exr.PIZ_COMPRESSION,tiled=True)
def read_chromatic(path):
    with exr.File(str(path),separate_channels=True) as f:return {n:c.pixels.copy() for n,c in f.channels().items()}
def read_rgb(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();rgb=np.stack([c[n].pixels for n in "RGB"],axis=2)
        return rgb, c["A"].pixels if "A" in c else np.ones(rgb.shape[:2],np.float32)
def read_beauty(path):
    with exr.File(str(path),separate_channels=True) as f:
        h=f.header();c=f.channels()
        assert set(c)==set("RGBA") and all(ch.type()==exr.FLOAT for ch in c.values())
        assert h["kimoAlphaMode"]=="straight" and "kimoDeepChromatic" not in h
        assert h["colorInteropID"]==COLOR["colorInteropID"] and h["whiteLuminance"]==100.
        return np.stack([c[n].pixels for n in "RGBA"],axis=2)
def oracle(source,bg):
    p=np.stack([source[n] for n in "RGB"],axis=2)
    if bg is None:
        assert all(np.all(source[n]==1.) for n in ("A","AR","AG","AB"))
        rgb=p.copy()
    else:
        alpha=np.stack([source["A"+n] for n in "RGB"],axis=2)
        rgb=(p.astype(np.float64)+(1.-alpha.astype(np.float64))*bg.astype(np.float64)).astype(np.float32)
        rgb=np.where(alpha==1.,p,rgb)
        rgb=np.where((alpha==0.)&(p==0.),bg,rgb)
    return np.dstack((rgb,np.ones(rgb.shape[:2],np.float32)))
def raw_sha(rgba):return hashlib.sha256(np.asarray(rgba,dtype="<f4").tobytes()).hexdigest()
def entry(n,path,background=None):
    j=dict(frame=n,source_path=str(path),sha256=sha(path))
    if background is not None:j["opaque_background"]=dict(path=str(background),sha256=sha(background))
    return j
def request(path,rows,width=W,height=H,first=FIRST):
    return dict(output_dir=str(path),width=width,height=height,first_frame=first,rate=RATE,
                gamut=0,reference_white_nits=100.,frames=rows)
def verify_package(receipt,out,expected,first=FIRST):
    package=receipt["package"];assert package["directory"]==str(out)
    manifest=out/"manifest.json";prov=out/"provenance.json"
    assert sha(manifest)==package["manifest_sha256"] and sha(prov)==package["provenance_sha256"]
    m=json.loads(manifest.read_text());p=json.loads(prov.read_text())
    assert m["schema"]=="kimo.verified-exr-sequence.1" and m["rate"]==RATE
    assert m["first_frame"]==first and m["gamut"]==0 and m["reference_white_nits"]==100.
    assert m["storage"]=="float32" and m["alpha"]=="straight" and m["transfer"]=="scene_linear"
    assert len(m["frames"])==len(expected)==len(p["frames"])
    assert p["source_consumed_bytes_and_final_full_sha_verified"] and not p["color_transform_applied"]
    for i,(row,want,r) in enumerate(zip(m["frames"],expected,package["frames"])):
        path=out/row["file"]
        assert row["frame"]==first+i and path.name==f"frame_{first+i:08}.exr"
        assert row["bytes"]==path.stat().st_size and row["sha256"]==sha(path)==r["sha256"]
        got=read_beauty(path)
        assert np.array_equal(got.view(np.uint32),want.view(np.uint32))
        assert r["straight_rgba_f32le_sha256"]==raw_sha(want)
        assert p["frames"][i]["output"]==r
    assert {p.name for p in out.iterdir()}=={"manifest.json","provenance.json"}|{x["file"] for x in m["frames"]}
    return m
def run(call,out,fixtures=FIXTURES):
    out.mkdir(parents=True,exist_ok=False)
    src=fixtures/"chromatic_finish_translucent.exr";opaque=fixtures/"chromatic_finish_opaque.exr"
    bg=fixtures/"chromatic_finish_bg_rgb.exr";bg_rgba=fixtures/"chromatic_finish_bg_rgba.exr"
    originals=[src,opaque,bg,bg_rgba];before={p:sha(p) for p in originals}
    rows=[entry(FIRST,src,bg),entry(FIRST+1,opaque),entry(FIRST+2,src,bg_rgba)]
    expected=[oracle(read_chromatic(src),read_rgb(bg)[0]),oracle(read_chromatic(opaque),None),
              oracle(read_chromatic(src),read_rgb(bg_rgba)[0])]
    records=[]
    def op(q,ok=True):
        try:r=call("finish_chromatic_exr_sequence",**q)
        except RuntimeError as e:
            assert not ok,e;records.append(dict(args=q,error=str(e)));return None
        assert ok,(q,r);records.append(dict(args=q,result=r));return r
    folder=out/"finished"
    r=op(request(folder,rows));verify_package(r,folder,expected)
    bad=[]
    # Existing finished package and late frame unresolved. No partial publish.
    bad.append(request(folder,rows))
    bad.append(request(out/"late_unresolved",[rows[0],entry(FIRST+1,src)]))
    bad.append(request(out/"source_no_bg",[entry(FIRST,src)]))
    for field,value in [("first_frame",FIRST+1),("rate",dict(num=48000,den=2002)),("gamut",1),("reference_white_nits",101.)]:
        q=request(out/f"bad-{field}",[rows[0]]);q[field]=value;bad.append(q)
    q=request(out/"bad_source_sha",[entry(FIRST,src,bg)]);q["frames"][0]["sha256"]="0"*64;bad.append(q)
    q=request(out/"bad_bg_sha",[entry(FIRST,src,bg)]);q["frames"][0]["opaque_background"]["sha256"]="0"*64;bad.append(q)
    # Matching content hashes do not authorize following file-level links
    # or Windows reparse files. Explicitly record whether the OS admitted
    # construction of the link fixture; this is not an NTFS race test.
    link_checks=set()
    source_link=out/"source-link.exr";bg_link=out/"background-link.exr"
    try:
        source_link.symlink_to(src.resolve());bg_link.symlink_to(bg.resolve())
    except OSError as e:
        if os.name!="nt" or getattr(e,"winerror",None)!=1314:raise
    else:
        for label,row in (("linked-source",entry(FIRST,source_link,bg)),("linked-bg",entry(FIRST,src,bg_link))):
            target=out/label;link_checks.add(target);bad.append(request(target,[row]))
    for fault in ("nonopaque","nan_hidden","wrong_chroma","wrong_white","alpha_tag","known_utility","unsupported_projection","half"):
        v=bg_arrays();a=np.ones((H,W),np.float32);head=h()
        if fault=="nonopaque":a[0,2]=.5
        elif fault=="nan_hidden":v[0,2,0]=np.nan # foreground R opaque at that pixel
        elif fault=="wrong_chroma":head["chromaticities"]=(.64,.33,.31,.60,.15,.06,.3127,.329)
        elif fault=="wrong_white":head["whiteLuminance"]=101.
        elif fault=="alpha_tag":head["kimoAlphaMode"]="component_associated"
        elif fault=="known_utility":head["name"]="shadow-transfer"
        elif fault=="unsupported_projection":head["horizontalFieldOfView"]=70.
        path=out/f"bg-{fault}.exr"
        if fault=="half":
            exr.File(h(),{n:v[:,:,i].astype(np.float16) for i,n in enumerate("RGB")}).write(str(path))
        else:write_background(path,v,a,attrs=head)
        bad.append(request(out/f"reject-bg-{fault}",[entry(FIRST,opaque,path)]))
    for fault in ("nonfinite","bad_alpha","general_unresolved","component_unresolved","missing_chroma","wrong_white","shifted","overflow"):
        values=read_chromatic(opaque);hdr={}
        if fault=="nonfinite":values["R"][0,0]=np.nan
        elif fault=="bad_alpha":values["AR"][0,0]=1.1
        elif fault=="general_unresolved":values["A"][0,0]=.99
        elif fault=="component_unresolved":values["AR"][0,0]=.99
        elif fault=="wrong_white":hdr["whiteLuminance"]=101.
        elif fault=="shifted":
            hdr["dataWindow"]=(np.array([1,0],np.int32),np.array([W,H-1],np.int32))
            hdr["displayWindow"]=hdr["dataWindow"]
        elif fault=="overflow":
            values["R"][0,1]=np.finfo(np.float32).max;values["AR"][0,1]=0.
        path=out/f"src-{fault}.exr"
        if fault=="missing_chroma":
            hdr=dict(h(),kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated");hdr.pop("chromaticities")
            exr.File(hdr,{n:exr.Channel(n,v,1,1,n.startswith("A")) for n,v in values.items()}).write(str(path))
        else:write_chromatic(path,values,hdr)
        target=None
        if fault=="overflow":
            target=out/"overflow_bg.exr";v=bg_arrays();v[0,1,0]=np.finfo(np.float32).max
            write_background(target,v)
        bad.append(request(out/f"reject-source-{fault}",[entry(FIRST,path,target)]))
    # Warm exact content then change only a source word at the same mtime.
    copy=out/"copy.exr";copy.write_bytes(src.read_bytes());st=copy.stat()
    q=request(out/"warm",[entry(FIRST,copy,bg)]);op(q)
    changed=bytearray(copy.read_bytes());changed[-1]^=1;copy.write_bytes(changed)
    os.utime(copy,ns=(st.st_atime_ns,st.st_mtime_ns));assert copy.stat().st_mtime_ns==st.st_mtime_ns
    q["output_dir"]=str(out/"same_stat_refused");bad.append(q)
    prior={p:sha(p) for p in folder.iterdir()}
    for q in bad:
        path=Path(q["output_dir"])
        old={p:sha(p) for p in path.iterdir()} if path.is_dir() else None
        op(q,False)
        if path in link_checks:
            assert any(word in records[-1]["error"] for word in ("nonsymlink","reparse-point")),records[-1]
        assert ({p:sha(p) for p in path.iterdir()} if path.is_dir() else None)==old
    assert prior=={p:sha(p) for p in folder.iterdir()} and all(sha(p)==v for p,v in before.items())
    assert not list(out.glob(".kimo-verified-sequence-*"))
    evidence=dict(sdk=exr.__version__,accepted=sum("result" in r for r in records),refused=sum("error" in r for r in records),
        output_frames=len(expected),exact_native_RGBA_words=len(expected)*W*H*4,
        all_metadata_clock_and_reviewed_source_sha_verified=True,originals_and_prior_unchanged=True,
        compressed_RGB_and_tiled_RGBA_backgrounds=True,late_failure_no_partial_publish=True,
        matching_digest_link_refusals=len(link_checks))
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));(out/"calls.json").write_text(json.dumps(records,indent=2));return evidence
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

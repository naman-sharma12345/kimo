#!/usr/bin/env python3
"""Actual SDK-authored, plate-qualified object/material contributions.
ASWF OpenEXR decodes full UINT64 identity words and original tuple dictionaries.
The brute-force optical cell oracle integrates the entire original population
jointly, before allocating each contributing cell term to its exact partition.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import sys
import tempfile

import numpy as np
import OpenEXR as exr

from chromatic_contributions_reference import (ROOT, FIRST, W, H, COL, LAYERS,
    read_original, pixel, rec, write, no_rgb, request as shot, sha, read_rgb,
    read_beauty, write_background, TOOL as PLATE_TOOL)
from deep_object_sequence_reference import IDS, replay
from deep_manifest_reference import group

TOOL = "render_verified_chromatic_deep_group_sequence"
MODEL = "reviewed_chromatic_joint_id_partition_contributions_v1"
FIX = ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_id_partitions"
LABELS = ("Hero", "Props", "SpectralGlass", "other")
# Deliberate collision: identical complete UINT64 words denote different
# components on Core and Flare; their two first IDs also share low words.
TUPLES = {
    "Core": (("hero","cyan"),("prop","silver"),("spark","aqua"),("trim","ink")),
    "Flare": (("prop","gold"),("hero","amber"),("spark","ruby"),("trim","bronze")),
    "Veil": (("pane","red_filter"),("pane","blue_filter"),("pane","grey"),("pane","clear")),
}
SELECTIONS = {
    "Hero": (("Core", TUPLES["Core"][0]),("Flare",TUPLES["Flare"][1])),
    "Props": (("Core",TUPLES["Core"][1]),),
    "SpectralGlass": (("Veil",TUPLES["Veil"][0]),),
}


def manifest(plate, *, labels=None):
    m = exr.IDManifest()
    entries = [(id_,list(parts)) for id_, parts in zip(IDS,labels or TUPLES[plate],strict=True)]
    m.add(group(["objectid0","objectid1"],["asset","material"],"id2",entries,exr.LIFETIME_SHOT))
    return m


def request(sources, backs, out, w=W, h=H):
    q=shot(sources,backs,out,w,h)
    q["groups"]=[dict(name=n,matches=[dict(plate=p,components=dict(asset=t[0],material=t[1]))
                 for p,t in reversed(v)]) for n,v in reversed(SELECTIONS.items())]
    return q


def author(path, rows, plate, w, h, i, omit_rgb=False):
    if omit_rgb:
        with tempfile.TemporaryDirectory() as tmp:
            raw=Path(tmp)/"raw.exr";write(raw,rows,w,h,i,man=manifest(plate));no_rgb(raw,path)
    else:write(path,rows,w,h,i,man=manifest(plate))


def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    a,b,c=LAYERS
    clear=(0.,)*4
    opaque=(1.,)*4
    black=(0.,)*3
    cases=[
        # Same group crosses two plate-local ID namespaces: a tiny +1
        # survives 2^75 signed cancellation only by accumulating original terms.
        {a:[rec(1,1,clear,(2.**75,0.,-2.),0),rec(2,2,clear,(1.,.5,0.),0)],
         b:[rec(3,3,clear,(-2.**75,-.25,1.),1)]},
        # Interleaved RGB/general extinction from both selected/unselected
        # objects inside each original plate and two independently named absorbers.
        {a:[rec(2,6,(.25,.5,.875,.75),(1.5,-.125,.75),0),
            rec(4,8,(.5,.25,.125,.125),(.125,.75,.25),1)],
         b:[rec(1,4,(.75,.25,.125,.125),(.75,.5,-.5),1),
            rec(3,4,(.125,.75,.5,.125),(.5,.125,.25),0)],
         c:[rec(2.5,5,(.875,.5,.0625,.25),black,0),
            rec(6,7,(.25,.5,.125,.75),black,1)]},
        # Simultaneous opaque point ties must divide the actual absorbed ray.
        {a:[rec(3,3,(1.,.5,1.,0.),(2.,-.25,1.),0)],
         b:[rec(3,3,(1.,1.,.5,0.),(-.5,.25,2.),0)],
         c:[rec(3,3,(1.,.25,.125,1.),black,0)]},
        # Selected hero behind unselected opaque sample of another plate.
        {a:[rec(4,4,opaque,(5.,5.,5.),0)],
         b:[rec(1,1,opaque,(.125,.25,.5),0)]},
        # General A extinguished although selected RGB emission is visible.
        {c:[rec(1,1,(0.,0.,0.,1.),black,1)],b:[rec(2,2,clear,(2.,2.,2.),1)]},
        # Cross-group HDR cancellation: rounded output groups alone lose +1.
        {a:[rec(1,1,clear,(2.**75,0.,0.),0),rec(2,2,clear,(1.,0.,0.),0)],
         b:[rec(3,3,clear,(-2.**75,0.,0.),0)]},
        {},
        # Same low word but different high words; no selected glass emission.
        {a:[rec(1,1,clear,(.125,0.,.25),1),rec(3,3,clear,(-1.,.5,.25),0)],
         c:[rec(2,2,(1.,0.,.25,.25),black,0)]},
    ]
    for i in range(2):
        for n in LAYERS:
            grid=[cases[(j+i)%len(cases)].get(n,[]) for j in range(W*H)]
            if i:grid=[list(reversed(row)) for row in grid]
            author(folder/f"{n}-{i}.exr",grid,n,W,H,i,n==c and not i)
        bg=np.empty((H,W,3),np.float32);bg[:]=(.25,.125,-.5)
        write_background(folder/f"back-{i}.exr",bg,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))


def original(path, layer):
    rows,audit,compressed=read_original(path,layer)
    with exr.File(str(path),separate_channels=True) as f:
        g=f.header()["idManifest"][0]
        dictionary={e.id():tuple(e.text()) for e in g}
        assert list(g.getComponents())==["asset","material"]
        selection={t:n for n,matches in SELECTIONS.items() for p,t in matches if p==layer}
        unique={}
        for components,label in selection.items():
            ids=[id_ for id_,fields in dictionary.items() if fields==components]
            assert len(ids)==1
            unique[ids[0]]=label
        resolved=sorted([dict(group=label,id=f"0x{id_:016x}",
                      components=dict(zip(g.getComponents(),dictionary[id_]))) for id_,label in unique.items()],
                      key=lambda d:(d["group"],d["id"]))
        ch=f.channels()
        counts=Counter()
        grouped=[]
        for i,row in enumerate(rows):
            if row:
                low=ch["objectid0"].pixels.flat[i];high=ch["objectid1"].pixels.flat[i]
                id_=[int(lo)|(int(hi)<<32) for lo,hi in zip(low,high,strict=True)]
                assert all(j in dictionary for j in id_)
                bins=[unique.get(j,"other") for j in id_]
                grouped.append([(n,*r[1:]) for n,r in zip(bins,row,strict=True)])
                counts.update(bins)
            else:grouped.append([])
    return grouped,audit,compressed,resolved,counts


def flat(path):
    with exr.File(str(path),separate_channels=True) as f:
        hdr=f.header();ch=f.channels()
        assert hdr["kimoDeepContributionProfile"]==MODEL
        assert all(v.type()==exr.FLOAT and v.pLinear==(n.startswith("ray.") or n.startswith("abs.")) for n,v in ch.items())
        return {n:v.pixels.copy() for n,v in ch.items()}


def check(receipt, dest, source, backs, w, h, previous=None):
    m=json.loads((dest/"manifest.json").read_text());p=json.loads((dest/"provenance.json").read_text())
    assert m==receipt["package"]["manifest"] and p==receipt["proof"]
    assert m["schema"]=="kimo.verified-chromatic-deep-group-contributions.1" and m["partition_labels"]==list(LABELS)
    for k in ("manifest","provenance"):assert sha(dest/(k+".json"))==receipt["package"][k+"_sha256"]
    metrics=dict(original_samples=0,bit_exact_words=0,words=0,max_ulps=0,max_closure_error=0.,unchanged_joint_float_words=0,frames=[])
    pictures=[];utilities=[]
    for i,(src,bg,row,proof) in enumerate(zip(source,backs,m["frames"],p["frames"],strict=True)):
        records=[];counts=Counter()
        for n,r in zip(LAYERS,proof["sources"],strict=True):
            rays,audit,comp,resolved,count=original(src[n],n)
            records.append(rays);counts.update(count)
            assert sha(src[n])==r["source"]["sha256"] and r["source"]["plate"]==n
            assert r["consumed_original_raw"]==audit and r["original_compressed_id_manifest_sha256"]==comp
            assert sorted(r["resolved_id_partitions"],key=lambda d:(d["group"],d["id"]))==resolved
            metrics["original_samples"]+=audit["samples"]
        count_by_label={n:counts[n] for n in LABELS}
        assert proof["partition_sample_counts"]==count_by_label
        path=dest/row["file"]
        assert row["bytes"]==path.stat().st_size and row["sha256"]==sha(path)
        gb=read_rgb(bg)[0].reshape(-1,3) if bg else None
        values=[pixel(a+b+c,None if gb is None else gb[j],labels=LABELS)
                for j,(a,b,c) in enumerate(zip(*records,strict=True))]
        planes=flat(path)
        assert set(planes)=={n for n in values[0] if not n.startswith("beauty.")}
        hsh=hashlib.sha256()
        for y in range(h):
            for n in sorted(planes):hsh.update(planes[n][y].astype("<f4").tobytes())
        assert hsh.hexdigest()==proof["native_float_scanline_planes_f32le_sha256"]
        if previous:
            with exr.File(str(previous/row["file"]),separate_channels=True) as f:
                old=f.channels()
                for n in planes:
                    if n.startswith(("ray.","joint.")):
                        assert np.array_equal(planes[n].view(np.uint32),old[n].pixels.view(np.uint32))
                        metrics["unchanged_joint_float_words"]+=w*h
        if bg:
            beauty=read_beauty(dest/"beauty"/row["file"])
            if previous:assert (dest/"beauty"/row["file"]).read_bytes()==(previous/"beauty"/row["file"]).read_bytes()
            pictures.append(beauty)
            for k,n in enumerate("RGB"):planes["beauty."+n]=beauty[:,:,k]
        for n,data in planes.items():
            want=np.array([r[n] for r in values],np.float32).reshape(h,w)
            aa=data.view(np.uint32);ww=want.view(np.uint32)
            dist=np.abs(aa.astype(np.int64)-ww.astype(np.int64))
            dist[data==want]=0
            assert int(dist.max())<=2,(n,int(dist.max()),data.flat[dist.argmax()],want.flat[dist.argmax()])
            metrics["max_ulps"]=max(metrics["max_ulps"],int(dist.max()))
            metrics["words"]+=w*h;metrics["bit_exact_words"]+=int(np.count_nonzero(aa==ww))
        for c in COL:
            closure=planes["ray.T"+c].astype(np.float64)+sum(planes["abs."+n+"."+c].astype(np.float64) for n in LABELS)
            e=float(np.max(np.abs(closure-1.)))
            assert e<2e-7
            metrics["max_closure_error"]=max(metrics["max_closure_error"],e)
        assert all(not np.any(planes["rad.SpectralGlass."+c]) for c in "RGB")
        utilities.append(planes);metrics["frames"].append(count_by_label)
    assert metrics["original_samples"]==p["aggregate_original_samples"]
    assert all(sum(f[n] for f in metrics["frames"])>0 for n in LABELS)
    return metrics,pictures,utilities


def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[{n:FIX/f"{n}-{i}.exr" for n in LAYERS} for i in range(2)];backs=[FIX/f"back-{i}.exr" for i in range(2)]
    original_hashes={p:sha(p) for row in src for p in row.values()}|{p:sha(p) for p in backs}
    whole=out/"whole-plate";call(PLATE_TOOL,**shot(src,backs,whole))
    dest=out/"partitions";q=request(src,backs,dest);r=call(TOOL,**q)
    m,images,planes=check(r,dest,src,backs,W,H,whole)
    assert planes[0]["rad.Hero.R"][0,0]==1. and planes[0]["joint.R"][0,0]==1.
    assert planes[0]["rad.Hero.R"][0,3]==0. and planes[0]["rad.other.R"][0,3]==.125
    assert planes[0]["rad.Hero.R"][0,5]+planes[0]["rad.other.R"][0,5]==0. and planes[0]["joint.R"][0,5]==1.
    alternate=out/"standalone"
    q2=request(src,[None]*2,alternate);q2["groups"].reverse()
    for g in q2["groups"]:g["matches"].reverse()
    b=call(TOOL,**q2);r2,_,_=check(b,alternate,src,[None]*2,W,H)
    assert not (alternate/"beauty").exists()
    assert [v["sha256"] for v in b["package"]["manifest"]["frames"]]==[v["sha256"] for v in r["package"]["manifest"]["frames"]]
    history=call("history_list");project=call("get_project");previous={p:sha(p) for p in dest.rglob("*") if p.is_file()}
    rejected=[]
    def refuse(label,q,needle):
        try:call(TOOL,**q)
        except RuntimeError as e:assert any(x in str(e) for x in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(q["output_dir"])!=dest:assert not Path(q["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
        rejected.append(label)
    refuse("no-clobber",q,"exists")
    for label,needle,mut in [
       ("overlap","disjoint",lambda q:q["groups"][1]["matches"].append(q["groups"][2]["matches"][0])),
       ("reserved-other","excluding reserved other",lambda q:q["groups"][0].update(name="other")),
       ("absent-namespace","known plate",lambda q:q["groups"][0]["matches"][0].update(plate="unreviewed")),
       ("incomplete-tuple","every exact component",lambda q:q["groups"][0]["matches"][0].update(components={"asset":"pane"})),
       ("absent-material","absent from IDManifest",lambda q:q["groups"][0]["matches"][0]["components"].update(material="missing")),
       ("missing-id-route",("explicit native identity","id_channel"),lambda q:q["plates"][0].pop("id_channel")),
       ("stale-late-input","SHA256",lambda q:q["frames"][1]["sources"][0].update(sha256="0"*64)),
    ]:
        bad=request(src,backs,out/label);mut(bad);refuse(label,bad,needle)
    # The identical source-byte digest is not required for different frames,
    # but changing any full dictionary tuple mid-shot must still fail closed.
    remap=out/"late-dictionary.exr"
    with exr.File(str(src[1]["Core"]),separate_channels=True) as f:
        hdr=f.header();labels=list(TUPLES["Core"]);labels[-1]=("trim","renamed")
        hdr["idManifest"]=manifest("Core",labels=labels);exr.File(hdr,f.channels()).write(str(remap))
    modified=[src[0],dict(src[1],Core=remap)]
    refuse("late-dictionary-remap",request(modified,backs,out/"unstable"),"semantics changed")
    # Rehashing a bad sample or ambiguous dictionary is not sufficient
    # authorization to invent a group identity.
    for label,needle in [("ambiguous-native-tuple","ambiguous full IDManifest"),("unknown-high-word","undeclared original native ID")]:
        alt=out/(label+".exr")
        with exr.File(str(src[1]["Core"]),separate_channels=True) as f:
            hdr=f.header();ch=f.channels()
            if label=="ambiguous-native-tuple":
                labels=list(TUPLES["Core"]);labels[-1]=labels[0]
                hdr["idManifest"]=manifest("Core",labels=labels)
            else:
                plane=ch["objectid1"].pixels.copy()
                j=next(j for j,v in enumerate(plane.flat) if v is not None and len(v))
                words=plane.flat[j].copy();words[0]=0x11119999;plane.flat[j]=words
                ch["objectid1"]=exr.Channel("objectid1",plane,1,1,True)
            exr.File(hdr,ch).write(str(alt))
        refuse(label,request([src[0],dict(src[1],Core=alt)],backs,out/label),needle)
    assert all(sha(p)==v for p,v in (previous|original_hashes).items())
    result=dict(sdk=exr.__version__,backed=m,utility_only=r2,refusals=rejected)
    (out/"evidence.json").write_text(json.dumps(result,indent=2))
    return result

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

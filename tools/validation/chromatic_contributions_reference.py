#!/usr/bin/env python3
"""Independent ASWF OpenEXR deep contribution proof. Brute-force optical cell
integration, original SDK words (including IDs), and actual named-FLOAT files.
Use --generate for the small self-contained native integration-test fixtures.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import struct
import sys

import numpy as np
import OpenEXR as exr

from chromatic_finish_reference import read_beauty, read_rgb, write_background
from chromatic_object_grade_reference import FIRST, RATE, ROOT, rec, write, manifest
from deep_delivery_reference import raw_attrs, dtype
from deep_object_sequence_reference import sha

TOOL = "render_verified_chromatic_deep_contribution_sequence"
MODEL = "reviewed_chromatic_joint_plate_contributions_v1"
FIX = ROOT / "crates/kimo-core/tests/fixtures/deep/chromatic_contributions"
LAYERS = ("Core", "Flare", "Veil")
COL = ("R", "G", "B", "A")
OP = ("AR", "AG", "AB", "A")
W, H = 8, 2


def reviewed(path):
    return dict(bytes=path.stat().st_size, sha256=sha(path))


def request(source, backs, out, w=W, h=H):
    plates = [dict(name=n, role="holdout" if n == "Veil" else "beauty",
                   id_channel="objectid0", id_high_channel="objectid1") for n in reversed(LAYERS)]
    frames = []
    for i, (src,bg) in enumerate(zip(source, backs, strict=True)):
        row = dict(frame=FIRST+i, sources=[dict(plate=n, source_path=str(src[n]), **reviewed(src[n])) for n in reversed(LAYERS)])
        if bg is not None:
            row["opaque_background"] = dict(path=str(bg), **reviewed(bg))
        frames.append(row)
    return dict(output_dir=str(out), width=w, height=h, first_frame=FIRST, rate=RATE, gamut=0,
                reference_white_nits=100., association="component_associated_scene_linear",
                overlap_model="homogeneous_optical_depth", coincident_points="simultaneous_optical_samples",
                plates=plates, frames=frames)


def pixel(rows, background, *, labels=LAYERS):
    # Each depth interval is reconstructed by scanning the complete original
    # population (not by borrowing Kimo's visibility weights or active set).
    ends = sorted({z for row in rows for z in row[1:3]})
    cells = []
    for i, z in enumerate(ends):
        cells.append([(r,1.) for r in rows if r[1] == r[2] == z])
        if i+1 < len(ends):
            b = ends[i+1]
            cells.append([(r,(b-z)/(r[2]-r[1])) for r in rows if r[1] < r[2] and r[1] <= z and b <= r[2]])
    out = {}
    for c, label in enumerate(COL):
        transmitted = 1.
        light = {n:[] for n in labels}
        absorb = {n:[] for n in labels}
        for cell in filter(None, cells):
            opaque = [r for r,f in cell if r[3+c] == 1.]
            if opaque:
                for r in opaque:
                    absorb[r[0]].append(transmitted/len(opaque))
                    if c < 3:
                        light[r[0]].append(transmitted*r[7+c]/len(opaque))
                transmitted = 0.
                break
            optical = [(-math.log1p(-r[3+c]),r,f) for r,f in cell]
            total = math.fsum(tau*f for tau,r,f in optical)
            scale = transmitted*(-math.expm1(-total)/total if total else 1.)
            for tau,r,f in optical:
                absorb[r[0]].append(scale*(tau*f))
                if c < 3:
                    light[r[0]].append(scale*(tau/r[3+c] if tau else 1.)*f*r[7+c])
            transmitted *= math.exp(-total)
        for n in labels:
            out[f"abs.{n}.{label}"] = math.fsum(absorb[n])
            if c < 3:
                out[f"rad.{n}.{label}"] = math.fsum(light[n])
        out["ray.T"+label] = transmitted
        # Sum original terms directly, NOT already-rounded per-plate FLOATs.
        if c < 3:
            terms = [v for pieces in light.values() for v in pieces]
            out["joint."+label] = math.fsum(terms)
            if background is not None:
                out["beauty."+label] = math.fsum(terms+[transmitted*float(background[c])])
    return out


def read_original(path, layer):
    with exr.File(str(path), separate_channels=True) as f:
        channels = f.channels()
        header = f.header()
        ids = {e.id() for e in header["idManifest"][0]}
        streams = {n:hashlib.sha256() for n in channels}
        counts = hashlib.sha256()
        records = []
        total = 0
        for i, aa in enumerate(channels["A"].pixels.flat):
            count = 0 if aa is None else len(aa)
            counts.update(struct.pack("<I",count))
            total += count
            samples = []
            if count:
                words = {n:ch.pixels.flat[i] for n,ch in channels.items()}
                for n, ch in channels.items():
                    streams[n].update(np.asarray(words[n],dtype=dtype(ch.type())).tobytes())
                for j in range(count):
                    id_ = int(words["objectid0"][j]) | int(words["objectid1"][j]) << 32
                    assert id_ in ids
                    rgb = tuple(float(words[n][j]) for n in "RGB") if "R" in channels else (0.,)*3
                    assert layer != "Veil" or not any(rgb)
                    samples.append((layer,*(float(words[n][j]) for n in ("Z","ZBack",*OP)),*rgb))
            records.append(samples)
        raw = dict(samples=total, sample_count_u32le_sha256=counts.hexdigest(),
                   native_planes_sha256={n:v.hexdigest() for n,v in streams.items()})
        compressed = hashlib.sha256(raw_attrs(path)[b"idManifest"][1]).hexdigest()
    return records, raw, compressed


def check(receipt, dest, source, backs, w, h):
    m = json.loads((dest/"manifest.json").read_text())
    p = json.loads((dest/"provenance.json").read_text())
    assert p == receipt["proof"] and m == receipt["package"]["manifest"]
    for k in ("manifest","provenance"):
        assert sha(dest/(k+".json")) == receipt["package"][k+"_sha256"]
    assert m["profile"] == "named_additive_radiance_absorbed_fractions_and_full_transmission_not_over"
    assert [v["name"] for v in m["plates"]] == list(LAYERS)
    assert bool(m["beauty"]) == (backs[0] is not None)
    metrics = dict(frames=len(source), native_pixels=0, original_samples=0, named_float_words=0, bit_exact_float_words=0,
                   max_absorption_closure_error=0., max_word_ulps=0, nonzero_holdout_absorption_pixels=0)
    pictures = []
    for i, (src,bg,frame,report) in enumerate(zip(source,backs,m["frames"],p["frames"],strict=True)):
        records = []
        for n,r in zip(LAYERS,report["sources"],strict=True):
            raw,audit,compressed = read_original(src[n],n)
            records.append(raw)
            assert report["frame"] == frame["frame"] == FIRST+i
            assert r["source"]["plate"] == n and r["source"]["sha256"] == sha(src[n])
            assert r["consumed_original_raw"] == audit and r["original_compressed_id_manifest_sha256"] == compressed
            metrics["original_samples"] += audit["samples"]
        path = dest/frame["file"]
        assert frame["bytes"] == path.stat().st_size and frame["sha256"] == sha(path)
        bgrgb = read_rgb(bg)[0] if bg else None
        expected = [pixel(a+b+c,None if bg is None else bgrgb.reshape(-1,3)[j])
                    for j,(a,b,c) in enumerate(zip(*records,strict=True))]
        with exr.File(str(path),separate_channels=True) as f:
            hdr = f.header()
            assert hdr["kimoDeepContributionProfile"] == MODEL and "kimoDeepChromatic" not in hdr
            channels = f.channels()
            assert set(channels) == {n for n in expected[0] if not n.startswith("beauty.")}
            assert set("RGBA").isdisjoint(channels)
            planes = {n:ch.pixels.copy() for n,ch in channels.items()}
            assert all(ch.type()==exr.FLOAT and ch.pLinear==(n.startswith("ray.") or n.startswith("abs.")) for n,ch in channels.items())
        hsh = hashlib.sha256()
        for y in range(h):
            for n in sorted(planes):
                hsh.update(planes[n][y].astype("<f4").tobytes())
        assert hsh.hexdigest() == report["native_float_scanline_planes_f32le_sha256"]
        if bg:
            beauty = read_beauty(dest/"beauty"/frame["file"])
            assert np.all(beauty[:,:,3]==1)
            for k,n in enumerate("RGB"):
                planes["beauty."+n] = beauty[:,:,k]
            pictures.append(beauty)
        for n, samples in planes.items():
            want = np.array([r[n] for r in expected],np.float32).reshape(h,w)
            assert np.isfinite(samples).all() and np.isfinite(want).all()
            delta = np.abs(samples.view(np.int32).astype(np.int64)-want.view(np.int32).astype(np.int64))
            delta[samples==want] = 0
            worst = int(delta.max())
            assert worst <= 2, (n, worst, samples.flat[delta.argmax()], want.flat[delta.argmax()])
            metrics["max_word_ulps"] = max(metrics["max_word_ulps"],worst)
            metrics["bit_exact_float_words"] += int(np.count_nonzero(samples.view(np.uint32) == want.view(np.uint32)))
            metrics["named_float_words"] += w*h
        for c in COL:
            closed = planes["ray.T"+c].astype(np.float64)+sum(planes["abs."+n+"."+c].astype(np.float64) for n in LAYERS)
            error = float(np.abs(closed-1).max())
            assert error < 2e-7
            metrics["max_absorption_closure_error"] = max(metrics["max_absorption_closure_error"],error)
        assert all(not np.any(planes["rad.Veil."+c]) for c in "RGB")
        metrics["nonzero_holdout_absorption_pixels"] += int(np.any(np.stack([planes["abs.Veil."+c] for c in COL]),axis=0).sum())
        metrics["native_pixels"] += w*h
    assert metrics["nonzero_holdout_absorption_pixels"] > 0
    assert metrics["original_samples"] == p["aggregate_original_samples"]
    return metrics, pictures


def no_rgb(source,target):
    with exr.File(str(source),separate_channels=True) as f:
        exr.File(f.header(),{n:ch for n,ch in f.channels().items() if n not in ("R","G","B")}).write(str(target))


def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    a,b,c = LAYERS
    # Six distinct effects: achromatic cancellation exceeding a binary64 mantissa,
    # two crossing volumes + absorber, coincident opaque surfaces, empty ray,
    # independent general-alpha extinction, and zero-alpha signed pure emission.
    clear = (0.,)*4
    cases=[
        {a:[rec(1,1,clear,(2.**75,0.,-2.),0),rec(2,2,clear,(1.,.5,0.),2)],
         b:[rec(3,3,clear,(-2.**75,-.25,1.),1)]},
        {a:[rec(2,6,(.25,.5,.875,.75),(1.5,-.125,.75),1)],
         b:[rec(1,4,(.75,.25,.125,.125),(.75,.5,-.5),2)],
         c:[rec(2.5,5,(.875,.5,.0625,.25),(0.,)*3,1)]},
        {a:[rec(3,3,(1.,.5,1.,0.),(2.,-.25,1.),0)],
         b:[rec(3,3,(1.,1.,.5,0.),(-.5,.25,2.),1)],
         c:[rec(3,3,(1.,.25,.125,1.),(0.,)*3,2)]},
        {},
        {c:[rec(1,1,(0.,0.,0.,1.),(0.,)*3,0)],b:[rec(2,2,clear,(2.,2.,2.),2)]},
        {a:[rec(3,3,clear,(-1.,.5,.25),1)],c:[rec(1,1,(1.,0.,.25,.25),(0.,)*3,0)]}
    ]
    for i in range(2):
        for n in LAYERS:
            grid=[cases[(j+i)%len(cases)].get(n,[]) for j in range(W*H)]
            target=folder/f"{n}-{i}.exr"
            if n==c and not i:
                import tempfile
                with tempfile.TemporaryDirectory() as t:
                    tmp=Path(t)/"source.exr";write(tmp,grid,W,H,i);no_rgb(tmp,target)
            else:write(target,grid,W,H,i)
        bg=np.empty((H,W,3),np.float32);bg[:]=(.25,.125,-.5)
        write_background(folder/f"back-{i}.exr",bg,np.ones((H,W),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))


def test(call, dest):
    dest.mkdir(parents=True,exist_ok=False)
    src=[{n:FIX/f"{n}-{i}.exr" for n in LAYERS} for i in range(2)]
    backs=[FIX/f"back-{i}.exr" for i in range(2)]
    out=dest/"with-backdrop"
    q=request(src,backs,out)
    original={p:sha(p) for sources in src for p in sources.values()} | {p:sha(p) for p in backs}
    r=call(TOOL,**q)
    first,_=check(r,out,src,backs,W,H)
    standalone=dest/"additive-only"
    none=[None,None]
    q2=request(src,none,standalone)
    q2["plates"].reverse()
    for row in q2["frames"]:row["sources"].reverse()
    r2=call(TOOL,**q2)
    second,_=check(r2,standalone,src,none,W,H)
    assert [v["sha256"] for v in r2["package"]["manifest"]["frames"]]==[v["sha256"] for v in r["package"]["manifest"]["frames"]]
    assert not (standalone/"beauty").exists()
    project,history=call("get_project"),call("history_list")
    prior={p:sha(p) for p in out.rglob("*") if p.is_file()}
    rejected=[]
    def refuse(label,q,needle):
        try:call(TOOL,**q)
        except RuntimeError as e:assert needle in str(e),(label,e)
        else:raise AssertionError(label)
        if Path(q["output_dir"])!=out:assert not Path(q["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==history
        assert not list(dest.glob(".kimo-deep-delivery-*"))
        rejected.append(label)
    refuse("existing-package",q,"exists")
    for label,needle,mutate in [
        ("promote-emission-to-holdout","nonzero emission",lambda q:q["plates"][1].update(role="holdout")),
        ("missing-frame-source","per-plate",lambda q:q["frames"][1]["sources"].pop()),
        ("unbound-IDs","undeclared original IDManifest",lambda q:(q["plates"][1].pop("id_channel"),q["plates"][1].pop("id_high_channel"))),
        ("stale-late-digest","SHA256",lambda q:q["frames"][1]["sources"][0].update(sha256="0"*64)),
        ("incomplete-finish","all or no",lambda q:q["frames"][1].pop("opaque_background")),
        ("ambiguous-name","duplicate",lambda q:q["plates"][0].update(name="Flare")),
        ("reused-original","duplicate original",lambda q:q["frames"][1]["sources"][0].update(source_path=str(src[0]["Veil"]))),
    ]:
        bad=request(src,backs,dest/label);mutate(bad);refuse(label,bad,needle)
    # An integrator who correctly re-reviews a different last frame must still
    # not be able to splice renamed identities into the middle of the shot.
    for label,needle in [("renamed-last-id","semantics changed"),("unknown-id-word","undeclared original native ID")]:
        alt=dest/(label+".exr")
        with exr.File(str(src[1]["Core"]),separate_channels=True) as f:
            hdr=dict(f.header()); channels=f.channels()
            if label=="renamed-last-id":
                hdr["idManifest"]=manifest(changed=True)
            else:
                plane=channels["objectid1"].pixels.copy()
                i=next(i for i,v in enumerate(plane.flat) if v is not None and len(v))
                data=plane.flat[i].copy();data[0]=0x61111111;plane.flat[i]=data
                channels["objectid1"]=exr.Channel("objectid1",plane,1,1,True)
            exr.File(hdr,channels).write(str(alt))
        changed=[src[0],dict(src[1],Core=alt)]
        refuse(label,request(changed,backs,dest/label),needle)
    assert all(sha(p)==h for p,h in (prior | original).items())
    metrics=dict(sdk=exr.__version__,with_back=first,without_back=second,refusals=rejected)
    (dest/"evidence.json").write_text(json.dumps(metrics,indent=2))
    return metrics


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__)
    a.add_argument("--generate",type=Path)
    a.add_argument("--mcp",type=Path);a.add_argument("--out",type=Path)
    o=a.parse_args()
    if o.generate:generate(o.generate)
    if o.mcp:
        sys.path.insert(0,str(ROOT/"examples"))
        from mcp_client import Kimo
        with Kimo(exe=str(o.mcp.resolve()),timeout=180) as k:print(json.dumps(test(k.call,o.out.resolve()),indent=2))


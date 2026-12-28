#!/usr/bin/env python3
"""Official SDK originals and independent 200-digit RGB basis/optical oracle.
The target 3x3 operator is not an opacity vector or a standard deep record.
"""
import argparse,hashlib,json,sys,shutil,struct
from decimal import Decimal as D,localcontext
from fractions import Fraction
from functools import lru_cache
from pathlib import Path

import numpy as np
import OpenEXR as exr
from chromatic_multipart_shot_reference import (ROOT,FIRST,W,H,LAYERS,FACILITY_ORDER,FIX,
    direct_args,read_part,shot,sha,read_rgb,compare_native)
from chromatic_light_group_shot_reference import optical_tau
from chromatic_depth_bands_reference import round_native
from chromatic_finish_reference import COLOR,write_background
from chromatic_contributions_reference import TOOL as OLD
TOOL="render_verified_chromatic_deep_affine_transport_sequence"
APPLY="apply_verified_chromatic_deep_affine_transport_sequence"
MODEL="reviewed_chromatic_deep_affine_transport_v1"
PRIM={
 0:("0.64","0.33","0.3","0.6","0.15","0.06","0.3127","0.3290","lin_rec709_scene"),
 1:("0.708","0.292","0.170","0.797","0.131","0.046","0.3127","0.3290","lin_rec2020_scene"),
 2:("0.680","0.320","0.265","0.690","0.150","0.060","0.3127","0.3290","lin_p3d65_scene"),
 3:("0.713","0.293","0.165","0.830","0.128","0.044","0.32168","0.33767","lin_ap1_scene"),
 4:("0.7347","0.2653","0","1","0.0001","-0.0770","0.32168","0.33767","lin_ap0_scene"),
}
BRADFORD=tuple(tuple(D(x) for x in r) for r in (("0.8951","0.2664","-0.1614"),("-0.7502","1.7135","0.0367"),("0.0389","-0.0685","1.0296")))
ID=tuple(tuple(D(i==j) for j in range(3)) for i in range(3))
def matmul(a,b):return tuple(tuple(sum(a[i][k]*b[k][j] for k in range(3)) for j in range(3)) for i in range(3))
def matvec(a,b):return tuple(sum(a[i][k]*b[k] for k in range(3)) for i in range(3))
def diagonal(v):return tuple(tuple(v[i] if i==j else D(0) for j in range(3)) for i in range(3))
def inverse(a):
    # Independent pivoted Gauss-Jordan, not Kimo's cofactor routine.
    a=[list(r)+list(e) for r,e in zip(a,ID,strict=True)]
    for j in range(3):
        k=max(range(j,3),key=lambda i:abs(a[i][j]));a[j],a[k]=a[k],a[j]
        f=a[j][j];a[j]=[v/f for v in a[j]]
        for i in range(3):
            if i!=j:
                f=a[i][j];a[i]=[x-f*y for x,y in zip(a[i],a[j],strict=True)]
    return tuple(tuple(r[3:]) for r in a)
def xyz(x,y):return x/y,D(1),(1-x-y)/y
def rgb_xyz(g):
    p=list(map(D,PRIM[g][:-1]));r,g,b,w=(xyz(*p[i:i+2]) for i in range(0,8,2))
    a=tuple(zip(r,g,b));return matmul(a,diagonal(matvec(inverse(a),w))),w
@lru_cache(maxsize=32)
def basis(source,target):
    with localcontext() as ctx:
        ctx.prec=200
        if source==target:return ID,ID
        s,ws=rgb_xyz(source);t,wt=rgb_xyz(target)
        a,b=matvec(BRADFORD,ws),matvec(BRADFORD,wt)
        m=matmul(inverse(t),matmul(inverse(BRADFORD),matmul(diagonal(tuple(y/x for x,y in zip(a,b))),matmul(BRADFORD,s))))
        return m,inverse(m)
def Df(v):return D(float(v))
def f32(v):
    # Exact binary32 rounding; no Decimal->binary64 double-rounding.
    return round_native(Fraction(v)) if v else np.float32(0.)
def raw_optical(rows):
    if not rows:return (D(0),)*3,(D(1),)*4
    ends=sorted({z for r in rows for z in r[1:3]});cells=[]
    with localcontext() as ctx:
        ctx.prec=200;one=D(1)
        for j,z in enumerate(ends):
            cells.append([(r,one) for r in rows if r[1]==r[2]==z])
            if j+1<len(ends):
                b=ends[j+1]
                cells.append([(r,(D(b)-D(z))/(D(r[2])-D(r[1]))) for r in rows if r[1]<r[2] and r[1]<=z and b<=r[2]])
        lights=[];ts=[]
        for c in range(4):
            ray=one;light=D(0)
            for cell in filter(None,cells):
                opaque=[r for r,f in cell if r[3+c]==1.]
                if opaque:
                    if c<3:light+=ray*sum(D(r[7+c]) for r in opaque)/D(len(opaque))
                    ray=D(0);break
                terms=[(optical_tau(r[3+c]),r,f) for r,f in cell]
                tau=sum(t*f for t,r,f in terms)
                tr=(-tau).exp()
                if c<3:
                    src=sum(D(r[7+c])*(t/D(r[3+c]) if t else one)*f for t,r,f in terms)
                    light+=ray*src*((one-tr)/tau if tau else one)
                ray*=tr
            # Transmission can also be derived directly from all original
            # opacity factors: interval tessellation cannot change it.
            product=one
            for r in rows:product*=one-D(r[3+c])
            assert abs(ray-product)<D("1e-190")
            ts.append(product)
            if c<3:lights.append(light)
        return tuple(lights),tuple(ts)
def oracle(rows,bg,source,target):
    if not rows:
        vals=(np.float32(0.),)*3+tuple(np.float32(i==j) for i in range(3) for j in range(3))+(np.float32(1.),)*4
        return vals,tuple(bg)+(np.float32(1.),)
    with localcontext() as ctx:
        ctx.prec=200
        light,t=raw_optical(rows);m,n=basis(source,target)
        L=matvec(m,light)
        P=diagonal(t[:3]) if source==target or t[0]==t[1]==t[2] else matmul(m,matmul(diagonal(t[:3]),n))
        v=tuple(f32(x) for x in (*L,*[x for row in P for x in row],*t))
        out=tuple(f32(L[i]+sum(P[i][j]*Df(bg[j]) for j in range(3))) for i in range(3))
        return v,out+(np.float32(1.),)
NAMES=["transport.L"+c for c in "RGB"]+["transport.M"+c+d for c in "RGB" for d in "RGB"]+["source.T"+c for c in "RGBA"]
def target_back(path,rgb,g,i):
    if g==0:
        write_background(path,rgb,np.ones(rgb.shape[:2],np.float32),attrs=dict(kimoPlateFrame=FIRST+i));return
    vals=PRIM[g]
    hdr=dict(COLOR,type=exr.scanlineimage,compression=exr.ZIP_COMPRESSION,kimoAlphaMode="straight",kimoPlateFrame=FIRST+i)
    hdr.pop("ocioColorSpace",None);hdr.pop("oiio:ColorSpace",None)
    hdr.update(colorInteropID=vals[-1],chromaticities=tuple(map(float,vals[:-1])),adoptedNeutral=np.array(list(map(float,vals[6:8])),np.float32))
    ch={n:np.ascontiguousarray(rgb[:,:,i],np.float32) for i,n in enumerate("RGB")};ch["A"]=np.ones(rgb.shape[:2],np.float32)
    exr.File(hdr,ch).write(str(path))
def request(src,backs,out,w=W,h=H,target=3,direct=False):
    q=direct_args(src,backs,out,w,h,parts=FACILITY_ORDER) if direct else shot(src,backs,out,w,h)
    return dict(q,target_gamut=target,adaptation="bradford")
def apply_request(src,backs,out):
    return dict(source_package_dir=str(src),manifest_sha256=sha(src/"manifest.json"),provenance_sha256=sha(src/"provenance.json"),
        output_dir=str(out),frames=[dict(frame=FIRST+i,opaque_background=dict(path=str(b),bytes=b.stat().st_size,sha256=sha(b))) for i,b in enumerate(backs)])
def channels(path,target):
    with exr.File(str(path),separate_channels=True) as f:
        h=f.header();ch=f.channels()
        assert h["kimoDeepAffineTransport"]==MODEL and h["kimoAffineAdaptation"]=="bradford" and h["kimoAffineTargetGamut"]==target
        assert h["colorInteropID"]==PRIM[target][-1] and set(ch)==set(NAMES)
        assert all(v.type()==exr.FLOAT and v.pLinear==(not n.startswith("transport.L")) for n,v in ch.items())
        return np.stack([ch[n].pixels for n in NAMES],axis=-1)
def read_beauty(path,target=None):
    with exr.File(str(path),separate_channels=True) as f:
        h=f.header();c=f.channels()
        assert set(c)==set("RGBA") and all(ch.type()==exr.FLOAT for ch in c.values())
        assert h["kimoAlphaMode"]=="straight" and "kimoDeepChromatic" not in h and "kimoDeepAffineTransport" not in h
        g=next(k for k,v in PRIM.items() if h["colorInteropID"]==v[-1])
        if target is not None:assert target==g
        assert h["whiteLuminance"]==100. and np.array_equal(np.asarray(h["chromaticities"],np.float32),np.asarray(PRIM[g][:-1],np.float32))
        return np.stack([c[n].pixels for n in "RGBA"],axis=2)
def original_rows(src,i,shared):
    if shared:
        parts=[read_part(src,FACILITY_ORDER.index(n),n) for n in LAYERS]
    else:
        parts=[read_part(src[n],0,n) for n in LAYERS]
    return [a+b+c for a,b,c in zip(*(p[-2] for p in parts),strict=True)],[p[4] for p in parts]
def words(metrics,label,got,want):
    a=got.view(np.uint32);b=want.view(np.uint32)
    d=np.abs(a.astype(np.int64)-b.astype(np.int64));d[got==want]=0
    # Near zero exact neutral identity is explicitly handled by both paths;
    # no absolute blanket tolerance that could hide signed cancellation.
    assert int(d.max())<=2,(label,int(d.max()),got.flat[d.argmax()],want.flat[d.argmax()])
    metrics[label+"_words"]=metrics.get(label+"_words",0)+got.size
    metrics[label+"_exact"]=metrics.get(label+"_exact",0)+int(np.count_nonzero(a==b))
    metrics[label+"_max_ulps"]=max(metrics.get(label+"_max_ulps",0),int(d.max()))
def check(receipt,dest,src,backs,target,w=W,h=H,shared=False):
    m=json.loads((dest/"manifest.json").read_text());p=json.loads((dest/"provenance.json").read_text())
    assert m==receipt["package"]["manifest"] and p==receipt["proof"] and m["target_gamut"]==target
    assert p["model"]==MODEL and m["profile"]=="full_signed_affine_target_transport_not_picture_or_alpha"
    for k in ("manifest","provenance"):assert sha(dest/(k+".json"))==receipt["package"][k+"_sha256"]
    a,b=basis(0,target)
    for got,want in [(p["basis"]["source_to_target_matrix_f64"],a),(p["basis"]["target_to_source_matrix_f64"],b)]:
        assert np.max(abs(np.asarray(got)-np.asarray(want,float)))<3e-14
    metrics=dict(original_samples=0,nonzero_cross_transport_pixels=0,naive_diagonal_max_abs_difference=0.)
    pictures=[];utilities=[]
    for i,(source,bg,row,report) in enumerate(zip(src,backs,m["frames"],p["frames"],strict=True)):
        rows,audits=original_rows(source,i,shared)
        assert all(a==r["consumed_original_raw"] for a,r in zip(audits,report["sources"],strict=True))
        metrics["original_samples"]+=sum(x["samples"] for x in audits)
        background=read_rgb(bg)[0] if bg else np.zeros((h,w,3),np.float32)
        v,beauty=zip(*(oracle(r,b,0,target) for r,b in zip(rows,background.reshape(-1,3),strict=True)),strict=True)
        v=np.array(v,np.float32).reshape(h,w,16);beauty=np.array(beauty,np.float32).reshape(h,w,4)
        got=channels(dest/row["file"],target)
        assert sha(dest/row["file"])==row["sha256"]
        hh=hashlib.sha256()
        for y in range(h):
            for name in sorted(NAMES):hh.update(got[y,:,NAMES.index(name)].astype("<f4").tobytes())
        assert hh.hexdigest()==report["native_float_scanline_planes_f32le_sha256"]
        words(metrics,"utility",got,v);utilities.append(got)
        matrix=got[:,:,3:12].reshape(h,w,3,3).copy()
        for j in range(3):matrix[:,:,j,j]=0.
        metrics["nonzero_cross_transport_pixels"]+=int(np.count_nonzero(np.any(matrix!=0.,axis=(2,3))))
        if bg:
            pic=read_beauty(dest/"beauty"/row["file"],target);words(metrics,"direct_beauty",pic,beauty);pictures.append(pic)
            naive=got[:,:,:3].astype(np.float64)+got[:,:,12:15].astype(np.float64)*background
            metrics["naive_diagonal_max_abs_difference"]=max(metrics["naive_diagonal_max_abs_difference"],float(abs(pic[:,:,:3]-naive).max()))
            assert report["stored_affine_precision"]["max_direct_vs_stored_absolute_error"]<=report["stored_affine_precision"]["max_stored_application_error_bound_including_two_output_roundings"]
    assert metrics["original_samples"]==p["aggregate_original_samples"]
    return metrics,pictures,utilities
def stored_oracle(v,b):
    if not any(v[:3]) and np.array_equal(v[3:12].reshape(3,3),np.eye(3,dtype=np.float32)):return tuple(b)+(np.float32(1.),)
    return tuple(round_native(Fraction(float(v[i]))+sum(Fraction(float(v[3+i*3+j]))*Fraction(float(b[j])) for j in range(3))) for i in range(3))+(np.float32(1.),)
def check_apply(receipt,dest,utilities,backs,direct=None):
    results=[];metrics=dict(words=0,exact=0,max_direct_reapply_absolute_error=0.,max_proven_storage_error_bound=0.)
    manifest=json.loads((dest/"manifest.json").read_text());target=manifest["gamut"]
    assert receipt["package"]["manifest_sha256"]==sha(dest/"manifest.json")
    assert receipt["package"]["provenance_sha256"]==sha(dest/"provenance.json")
    for i,(v,b,r,proof) in enumerate(zip(utilities,backs,receipt["package"]["frames"],receipt["proof"]["frames"],strict=True)):
        bg=read_rgb(b)[0];h,w=bg.shape[:2]
        exp=np.array([stored_oracle(x,y) for x,y in zip(v.reshape(-1,16),bg.reshape(-1,3),strict=True)],np.float32).reshape(h,w,4)
        got=read_beauty(dest/r["file"],target);assert np.array_equal(exp.view(np.uint32),got.view(np.uint32)),(i,float(abs(exp-got).max()))
        bound=proof["stored_affine_precision"]["max_stored_application_error_bound_including_two_output_roundings"]
        if direct is not None:
            e=float(abs(direct[i].astype(np.float64)-got.astype(np.float64)).max());assert e<=bound
            metrics["max_direct_reapply_absolute_error"]=max(metrics["max_direct_reapply_absolute_error"],e)
        metrics["max_proven_storage_error_bound"]=max(metrics["max_proven_storage_error_bound"],bound)
        metrics["words"]+=got.size;metrics["exact"]+=got.size;results.append(got)
    return metrics,results

def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[{n:FIX/f"{n}-{i}.exr" for n in LAYERS} for i in range(2)]
    facility=[FIX/f"facility-{i}.exr" for i in range(2)]
    backgrounds={}
    for g in (0,1,3):
        mixed=[];units=[]
        for i in range(2):
            bg=np.empty((H,W,3),np.float32);bg[:]=(.25,-.125,.75)
            # Independent opaque target vectors, signed and over-unity.
            bg[1,6]=(-0.,.125,-0.) if g else (0.,.125,0.)
            path=out/f"back-{g}-{i}.exr";target_back(path,bg,g,i);mixed.append(path)
            u=np.eye(3,dtype=np.float32)[(np.arange(W*H).reshape(H,W)+i)%3]
            path=out/f"basis-{g}-{i}.exr";target_back(path,u,g,i);units.append(path)
        backgrounds[g]=(mixed,units)
    original={p:sha(p) for p in facility+[p for row in src for p in row.values()]+[p for pair in backgrounds.values() for q in pair for p in q]}
    metrics={}
    for g in (0,1,3):
        mixed,units=backgrounds[g]
        dest=out/f"direct-{g}";r=call(TOOL,**request(src,mixed,dest,target=g))
        m,pics,util=check(r,dest,src,mixed,g);metrics[str(g)]={"direct":m}
        unit=out/f"unit-direct-{g}";u=call(TOOL,**request(src,units,unit,target=g))
        um,up,vu=check(u,unit,src,units,g);metrics[str(g)]["unit_direct"]=um
        assert all(np.array_equal(a.view(np.uint32),b.view(np.uint32)) for a,b in zip(util,vu,strict=True))
        applied=out/f"applied-{g}";a=call(APPLY,**apply_request(dest,units,applied));metrics[str(g)]["stored_new_background"],_=check_apply(a,applied,util,units,up)
        if g==0:
            old=out/"original-same-basis";o=call(OLD,**shot(src,mixed,old))
            for i,row in enumerate(o["package"]["manifest"]["frames"]):
                with exr.File(str(old/row["file"]),separate_channels=True) as f:
                    c=f.channels()
                    for j,n in enumerate("RGB"):assert np.array_equal(c["joint."+n].pixels.view(np.uint32),util[i][:,:,j].view(np.uint32))
                    for j,n in enumerate("RGBA"):assert np.array_equal(c["ray.T"+n].pixels.view(np.uint32),util[i][:,:,12+j].view(np.uint32))
                assert np.array_equal(read_beauty(old/"beauty"/row["file"]).view(np.uint32),pics[i].view(np.uint32))
    utility_only=out/"utility-only"
    ur=call(TOOL,**request(src,[None]*2,utility_only,target=3))
    um,_,uv=check(ur,utility_only,src,[None]*2,3)
    assert not (utility_only/"beauty").exists() and ur["package"]["manifest"]["beauty"] is None
    assert all(f["stored_affine_precision"]["max_stored_coefficient_quantization_bound"]>0 for f in ur["proof"]["frames"])
    applied=out/"applied-utility-only";a=call(APPLY,**apply_request(utility_only,backgrounds[3][1],applied))
    metrics["utility_only"]=um;metrics["stored_utility_only_new_backing"],_=check_apply(a,applied,uv,backgrounds[3][1])
    for f in applied.glob("frame_*.exr"):assert np.array_equal(read_beauty(f).view(np.uint32),read_beauty(out/"applied-3"/f.name).view(np.uint32))
    dest=out/"direct-multipart";r=call(TOOL,**request(facility,backgrounds[3][0],dest,target=3,direct=True))
    metrics["external_sdk_multipart"],_,_=check(r,dest,facility,backgrounds[3][0],3,shared=True)
    for f in (out/"direct-3").glob("frame_*.exr"):assert f.read_bytes()==(dest/f.name).read_bytes()
    project=call("get_project");hist=call("history_list");refusals=[]
    def refuse(label,tool,q,needle):
        try:call(tool,**q)
        except RuntimeError as e:assert any(k in str(e) for k in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if label!="no-clobber":assert not Path(q["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==hist
        refusals.append(label)
    q=request(src,backgrounds[3][0],out/"direct-3",target=3);refuse("no-clobber",TOOL,q,"exists")
    for label,needle,edit in [
        ("wrong-adaptation","explicit Bradford",lambda q:q.update(adaptation="none")),
        ("unsupported-target","known scene-linear gamut",lambda q:q.update(target_gamut=7)),
        ("wrong-source-basis","exact nominal",lambda q:q.update(gamut=1)),
        ("wrong-target-backdrop",("color basis disagrees","color/raster metadata"),lambda q:q["frames"][0].update(opaque_background=shot(src,backgrounds[0][0],out/"unused")["frames"][0]["opaque_background"])),
        ("stale-part","SHA256",lambda q:q["frames"][1]["sources"][0].update(sha256="0"*64)),
    ]:
        q=request(src,backgrounds[3][0],out/label,target=3);edit(q);refuse(label,TOOL,q,needle)
    q=apply_request(out/"direct-3",backgrounds[3][1],out/"stale-manifest");q["manifest_sha256"]="0"*64;refuse("stale-manifest",APPLY,q,"manifest/provenance hash")
    q=apply_request(out/"direct-3",backgrounds[3][1],out/"stale-provenance");q["provenance_sha256"]="0"*64;refuse("stale-provenance",APPLY,q,"manifest/provenance hash")
    q=apply_request(out/"direct-3",backgrounds[1][1],out/"wrong-apply-color");refuse("wrong-apply-color",APPLY,q,("color basis disagrees","color/raster metadata"))
    q=apply_request(out/"direct-3",backgrounds[3][1],out/"wrong-frame");q["frames"][1]["frame"]+=1;refuse("wrong-frame",APPLY,q,"exact reviewed frame")
    # A newly reviewed utility SHA and word hash cannot authorize an
    # impossible operator. Alter the actual native FLOAT coefficient in its
    # original uncompressed scanline, rehash the EXR/manifest/provenance,
    # and require genuine matrix/basis admission rather than stale SHA.
    for target,delta,needle in [(3,.5,"contradicts source residual"),(0,1e-30,"exact diagonal source residual")]:
        label=f"rehash-impossible-operator-{target}";bad=out/(label+"-input")
        shutil.copytree(out/f"direct-{target}",bad)
        frame=bad/f"frame_{FIRST:08}.exr";raw=bytearray(frame.read_bytes());pos=8
        while raw[pos]:
            pos=raw.index(0,pos)+1;pos=raw.index(0,pos)+1
            n=struct.unpack_from("<I",raw,pos)[0];pos+=4+n
        first=struct.unpack_from("<Q",raw,pos+1)[0]
        idx=sorted(NAMES).index("transport.MRG")
        off=first+8+4*idx*W;old=struct.unpack_from("<f",raw,off)[0]
        struct.pack_into("<f",raw,off,old+delta);frame.write_bytes(raw)
        a=channels(frame,target);hh=hashlib.sha256()
        for y in range(H):
            for name in sorted(NAMES):hh.update(a[y,:,NAMES.index(name)].astype("<f4").tobytes())
        mp=bad/"manifest.json";pp=bad/"provenance.json";m=json.loads(mp.read_text());p=json.loads(pp.read_text())
        m["frames"][0]["sha256"]=sha(frame);p["frames"][0]["native_float_scanline_planes_f32le_sha256"]=hh.hexdigest()
        mp.write_text(json.dumps(m));pp.write_text(json.dumps(p))
        before=sha(frame)
        refuse(label,APPLY,apply_request(bad,backgrounds[target][1],out/label),needle)
        assert sha(frame)==before
    assert all(sha(p)==v for p,v in original.items())
    metrics["refusals"]=refusals;metrics["sdk"]=exr.__version__;metrics["same_basis_legacy_word_exact"]=True
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=240) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

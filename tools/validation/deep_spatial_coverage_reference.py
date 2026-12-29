#!/usr/bin/env python3
"""External SDK exact renderer-native 4x4 mask correlations: directly
reconstruct independent original optical micro-rays at 200 decimal digits,
then average all unrounded original components and actual backing samples."""
import argparse,hashlib,json,struct,sys,os
from decimal import Decimal as D,localcontext
from fractions import Fraction
from functools import lru_cache
from pathlib import Path
import numpy as np
import OpenEXR as exr
from deep_object_sequence_reference import ROOT,FIRST,RATE,IDS,manifest,sha,replay
from deep_delivery_reference import bits,dtype,raw_attrs
from chromatic_finish_reference import COLOR,PROFILE,read_beauty
from chromatic_deep_shutter_reference import optical,rounded,LEDGERS,LAYERS
from deep_reference import packed_deep_parts
TOOL="render_verified_chromatic_deep_spatial_coverage_sequence"
MODEL="reviewed_native_chromatic_deep_correlated_micro_ray_v1"
GRID_MODEL="renderer_4x4_equal_texel_center_row_major_v1"
CONTRACT="reviewed_unaveraged_constant_optics_on_native_mask_lanes"
BACK_CONTRACT="reviewed_actual_4x_center_grid_opaque_rgb"
MASK="coverage.mask"
W,H=8,2
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/spatial_coverage"
OPT=("Z","ZBack","AR","AG","AB","A","R","G","B")
def grid_id(i):return hashlib.sha256(f"independently reviewed actual 4x4 camera projection grid {FIRST+i}".encode()).hexdigest()
def tags(i,role):
    return dict(kimoDeepSpatialGridId=grid_id(i),kimoDeepSpatialGridModel=GRID_MODEL,kimoDeepSpatialContract=BACK_CONTRACT if role=="registered_4x_opaque_backing" else CONTRACT,kimoDeepSpatialRole=role,
        kimoPlateFrame=FIRST+i,kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=Fraction(RATE["num"],RATE["den"]))
def rec(z,b,a,rgb,id_,mask):return (z,b,*a,*rgb,id_,mask)
def author(path,grid,plate,i,w=W,h=H,zero_rgb=False):
    names=OPT if plate!="Veil" or zero_rgb else OPT[:6]
    a={n:np.empty((h,w),object) for n in (*names,"objectid0","objectid1",MASK)}
    for p,row in enumerate(grid):
        for k,n in enumerate(names):
            a[n].flat[p]=np.array([r[k] for r in row],np.float16 if n=="ZBack" else np.float32) if row else None
        ids=[IDS[r[-2]] if r[-2] in range(len(IDS)) else r[-2] for r in row]
        for n,v in (("objectid0",[x&0xffffffff for x in ids]),("objectid1",[x>>32 for x in ids]),(MASK,[r[-1] for r in row])):
            a[n].flat[p]=np.array(v,np.uint32) if row else None
    tiled=(i+LAYERS.index(plate))%2==1
    hd=dict(COLOR,type=exr.deeptile if tiled else exr.deepscanline,compression=exr.ZIPS_COMPRESSION if tiled else exr.NO_COMPRESSION,
        kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated",idManifest=manifest(),**tags(i,"original_unaveraged_micro_ray_absorption_only_holdout" if plate=="Veil" else "original_unaveraged_micro_ray_beauty"))
    if tiled:
        t=exr.TileDescription();t.xSize=min(64,w);t.ySize=min(32,h);t.mode=exr.ONE_LEVEL;hd["tiles"]=t
    exr.File(hd,{n:exr.Channel(n,v,1,1,n not in "RGB") for n,v in a.items()}).write(str(path))
def backing_author(path,rgb,i,alpha=True,compression=exr.NO_COMPRESSION):
    h=dict(COLOR,type=exr.scanlineimage,compression=compression,**tags(i,"registered_4x_opaque_backing"))
    c={n:exr.Channel(n,np.ascontiguousarray(rgb[:,:,k],np.float32),1,1,False) for k,n in enumerate("RGB")}
    if alpha:h["kimoAlphaMode"]="straight";c["A"]=exr.Channel("A",np.ones(rgb.shape[:2],np.float32),1,1,True)
    exr.File(h,c).write(str(path))
def fixture(i):
    op=(1.,)*4;clr=(0.,)*4;black=(0.,)*3
    # Same covered half vs disjoint covered halves: effective whole-pixel
    # alpha loses the crucial visibility correlation. Lane-specific opaque
    # backing covariance is a second independent spatial effect.
    cases=[
       {"Core":[rec(1,1,op,(1.,0.,0.),0,0x00ff)],"Flare":[rec(2,2,op,(0.,1.,0.),1,0x00ff)]},
       {"Core":[rec(1,1,op,(1.,0.,0.),0,0x00ff)],"Flare":[rec(2,2,op,(0.,1.,0.),1,0xff00)]},
       {"Core":[rec(1,5,(.75,.25,.5,.875),(.5,-.125,.25),0,0x5a5a),rec(4,4,(.125,.5,.75,.25),(.125,.5,.25),1,0x00f0)],
        "Flare":[rec(2,7,(.125,.5,.875,.25),(.125,.25,1.),2,0xaaff)],
        "Veil":[rec(2.5,6,(.625,.5,.125,.75),black,3,0xaaaa)]},
       {"Core":[rec(1,1,clr,(2.**75,-2.**75,0.),0,0x0001),rec(2,2,clr,(1.,-.5,.25),2,0x0004)],
        "Flare":[rec(3,3,clr,(-2.**75,2.**75,0.),1,0x0002)]},
       {"Core":[rec(3,3,(1.,.5,1.,0.),(2.,-.25,1.),0,0xa5a5)],"Flare":[rec(3,3,(1.,1.,.5,0.),(-.5,.25,2.),1,0x0ff0)],
        "Veil":[rec(3,3,(1.,.25,.125,1.),black,0,0x1111)]},
       {},
       {"Core":[rec(1,1,(0.,0.,0.,1.),(.5,.25,.125),1,0x00ff)],"Flare":[rec(2,2,clr,(.125,-.25,.5),2,0xffff)],
        "Veil":[rec(1.5,2.5,(0.,.25,.75,0.),black,3,0x00cc)]},
       {"Core":[rec(3,3,op,(8.,.25,.5),0,0x6666),rec(1,1,op,(.125,.25,.5),1,0x6666)],
        "Flare":[rec(2,4,(.25,.5,.75,.5),(.125,.5,.75),2,0x9999)],"Veil":[rec(2.,2.,(.25,.75,.5,.25),black,1,0xffff)]},
    ]
    return [cases[(p+i)%len(cases)] for p in range(W*H)]
def fixture_bg(i):
    bg=np.zeros((4*H,4*W,3),np.float32)
    for y in range(H):
        for x in range(W):
            j=(y*W+x+i)%8
            for lane in range(16):
                v=(2.,.5,.125) if lane<8 else (.25,.125,.5)
                if j==3:v=(0.,0.,0.)
                if j==5:v=(-0.,.25,-0.)
                bg[4*y+lane//4,4*x+lane%4]=v
    return bg
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    for i in range(2):
        grid=fixture(i)
        for n in LAYERS:
            rows=[r.get(n,[]) for r in grid]
            if i:rows=[list(reversed(r)) for r in rows]
            author(folder/f"{n}-{i}.exr",rows,n,i)
        backing_author(folder/f"back-{i}.exr",fixture_bg(i),i,alpha=bool(i))
def request(sources,backs,out,w=W,h=H,parts=None):
    q=dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,association="component_associated_scene_linear",
        overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",spatial_grid_model=GRID_MODEL,coverage_contract=CONTRACT,
        plates=[dict(name=n,role="holdout" if n=="Veil" else "beauty",id_channel="objectid0",id_high_channel="objectid1") for n in reversed(LAYERS)],frames=[])
    for i,(src,b) in enumerate(zip(sources,backs,strict=True)):
        def source(n):
            p=src[n];x=dict(plate=n,source_path=str(p),bytes=p.stat().st_size,sha256=sha(p))
            if parts:x.update(source_part_index=parts.index(n),source_part_name=n)
            return x
        f=dict(frame=FIRST+i,camera_sample_grid_id=grid_id(i),sources=[source(n) for n in reversed(LAYERS)])
        if b:f["opaque_background"]=dict(path=str(b),bytes=b.stat().st_size,sha256=sha(b))
        q["frames"].append(f)
    return q
def original(path,plate,index=None):
    with exr.File(str(path),separate_channels=True) as f:
        part=f.parts[0 if index is None else index];h=part.header;c=part.channels
        assert c[MASK].type()==exr.UINT and c[MASK].pLinear and c[MASK].xSampling==c[MASK].ySampling==1
        ids={e.id() for e in h["idManifest"][0]};ct=hashlib.sha256();planes={n:hashlib.sha256() for n in c};total=0;rows=[]
        for i,a in enumerate(c["A"].pixels.flat):
            n=0 if a is None else len(a);ct.update(struct.pack("<I",n));total+=n;records=[]
            if n:
                v={k:x.pixels.flat[i] for k,x in c.items()}
                for k,x in v.items():planes[k].update(bits(x,c[k].type()))
                for j in range(n):
                    id_=int(v["objectid0"][j])|(int(v["objectid1"][j])<<32);assert id_ in ids
                    mask=int(v[MASK][j]);assert 0<mask<=0xffff
                    rgb=tuple(float(v[k][j]) for k in "RGB") if "R" in v else (0.,)*3
                    assert plate!="Veil" or not any(rgb)
                    records.append((mask,(plate,*(float(v[k][j]) for k in OPT[:6]),*rgb)))
            rows.append(records)
    raw=dict(sample_count_u32le_sha256=ct.hexdigest(),native_planes_sha256={n:h.hexdigest() for n,h in planes.items()},samples=total)
    attrs=raw_attrs(path) if index is None else packed_deep_parts(path)[1][index]
    return rows,raw,hashlib.sha256(attrs[b"idManifest"][1]).hexdigest()
def backdrop(path):
    if path is None:return None,None
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();assert set(c) in (set("RGB"),set("RGBA"))
        if "A" in c:assert np.all(c["A"].pixels==1.)
        a=np.stack([c[k].pixels.copy() for k in "RGB"],-1)
        proof={n:hashlib.sha256(x.pixels.astype("<f4").tobytes()).hexdigest() for n,x in c.items()}
    return a,proof
@lru_cache(maxsize=65536)
def solve(records):return optical(records)
def spatial_pixel(records,bg,diagnostic=True):
    # Explicit independent discrete rays: the original renderer mask tells
    # which complete original sample exists on each spatial lane. Never
    # scale its optical opacity by mask population and never share a lane's
    # background with another ray.
    with localcontext() as ctx:
        ctx.prec=200;L=[D(0)]*3;T=[D(0)]*4;led=[D(0)]*len(LEDGERS);beauty=[D(0)]*3;mean_bg=[D(0)]*3
        count=empty=pts=vol=0;max_n=0;unaffected=True
        for i in range(16):
            rr=tuple(r for m,r in records if m&(1<<i));count+=len(rr);empty+=int(not rr);max_n=max(max_n,len(rr))
            pts+=sum(r[1]==r[2] for r in rr);vol+=sum(r[1]!=r[2] for r in rr)
            l,t,ledger=solve(rr)
            if any(v!=0 for v in l) or any(v!=1 for v in t[:3]):unaffected=False
            for c in range(4):T[c]+=t[c]
            for c in range(3):
                L[c]+=l[c]
                if bg is not None:
                    v=D(float(bg[i,c]));mean_bg[c]+=v;beauty[c]+=l[c]+t[c]*v
            for k,v in enumerate(ledger):led[k]+=v
        L=[x/16 for x in L];T=[x/16 for x in T];led=[x/16 for x in led]
        data={"spatial.L"+c:rounded(L[k]) for k,c in enumerate("RGB")}
        data.update({"spatial.T"+c:rounded(T[k]) for k,c in enumerate("RGBA")})
        data.update({k:rounded(v) for k,v in zip(LEDGERS,led,strict=True)})
        constant=bg is not None and np.all(bg.view(np.uint32)==bg[0].view(np.uint32))
        pic=None;cov=0.;naive_error=0.;naive_pic=None
        if bg is not None:
            mean_bg=[x/16 for x in mean_bg];beauty=[x/16 for x in beauty]
            pic=tuple(bg[0])+(np.float32(1.),) if unaffected and constant else (*[rounded(x) for x in beauty],np.float32(1.))
            if diagnostic:
                cov=float(max(abs(beauty[k]-(L[k]+T[k]*mean_bg[k])) for k in range(3)))
                # Deliberately incorrect alternative: collapse each occupied
                # record's original optical opacity and light by popcount,
                # then jointly composite this single pixel-average ray.
                naive_records=tuple((r[0],r[1],r[2],*[v*m.bit_count()/16 for v in r[3:]]) for m,r in records)
                nl,nt,_=solve(naive_records)
                wrong=[nl[k]+nt[k]*mean_bg[k] for k in range(3)]
                naive_pic=(*[rounded(v) for v in wrong],np.float32(1.))
                naive_error=float(max(abs(beauty[k]-wrong[k]) for k in range(3)))
        return data,pic,naive_pic,dict(active_mask_lane_records=count,empty_micro_rays=empty,lane_point_records=pts,lane_volume_records=vol,max_lane=max_n,unaffected=unaffected,constant_unaffected=unaffected and constant,covariance_error=cov,naive_coverage_error=naive_error)
def check(r,out,sources,backs,w=W,h=H,parts=None,diagnostic=True):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert p==r["proof"] and m==r["package"]["manifest"] and p["model"]==MODEL and p["distinct_physical_original_handles_verified"]
    for n in ("manifest","provenance"):assert sha(out/(n+".json"))==r["package"][n+"_sha256"]
    metrics=dict(original_samples=0,active_mask_lane_records=0,empty_micro_rays=0,lane_point_records=0,lane_volume_records=0,max_lane=0,utility_words=0,utility_exact=0,utility_max_ulps=0,beauty_words=0,beauty_exact=0,beauty_max_ulps=0,unaffected_pixels=0,max_wrong_mean_covariance_error=0.,max_wrong_mask_coverage_error=0.,max_stored_absorption_closure_error=0.)
    pictures=[];naive_pics=[];unaffected_masks=[]
    def compare(got,want,kind):
        a=got.view(np.uint32);b=want.view(np.uint32);dist=np.abs(a.astype(np.int64)-b.astype(np.int64));dist[got==want]=0
        assert int(dist.max())<=2,(kind,int(dist.max()),got.flat[dist.argmax()],want.flat[dist.argmax()])
        metrics[kind+"_words"]+=got.size;metrics[kind+"_exact"]+=int((a==b).sum());metrics[kind+"_max_ulps"]=max(metrics[kind+"_max_ulps"],int(dist.max()))
    for i,(src,b,fr,pf) in enumerate(zip(sources,backs,m["frames"],p["frames"],strict=True)):
        lists=[];n=0
        for plate,report in zip(LAYERS,pf["sources"],strict=True):
            assert report["source"]["plate"]==plate
            rr,audit,dictionary=original(src[plate],plate,None if parts is None else parts.index(plate));lists.append(rr);n+=audit["samples"]
            assert audit==report["consumed_original_raw"] and dictionary==report["original_compressed_id_manifest_sha256"]
        bg,bproof=backdrop(b);assert bproof==pf["original_4x_backing_native_planes_f32le_sha256"] and pf["camera_sample_grid_id"]==grid_id(i)
        metrics["original_samples"]+=n
        sums=dict(active_mask_lane_records=0,empty_micro_rays=0,lane_point_records=0,lane_volume_records=0,max_lane=0,unaffected=0,constant_unaffected=0)
        vals=[];pics=[];bad=[];outside=[]
        for j,rays in enumerate(zip(*lists,strict=True)):
            rr=[v for l in rays for v in l]
            y,x=divmod(j,w);bb=None if bg is None else bg[y*4:y*4+4,x*4:x*4+4].reshape(16,3)
            result,pc,nv,s=spatial_pixel(rr,bb,diagnostic)
            vals.append(result)
            if pc is not None:pics.append(pc)
            if nv is not None:bad.append(nv)
            outside.append(s["unaffected"])
            for k in ("active_mask_lane_records","empty_micro_rays","lane_point_records","lane_volume_records","unaffected","constant_unaffected"):sums[k]+=s[k]
            sums["max_lane"]=max(sums["max_lane"],s["max_lane"])
            metrics["max_wrong_mean_covariance_error"]=max(metrics["max_wrong_mean_covariance_error"],s["covariance_error"])
            metrics["max_wrong_mask_coverage_error"]=max(metrics["max_wrong_mask_coverage_error"],s["naive_coverage_error"])
        assert pf["stats"]["original_native_records"]==n and pf["stats"]["micro_rays"]==w*h*16
        for k in ("active_mask_lane_records","empty_micro_rays","lane_point_records","lane_volume_records"):assert sums[k]==pf["stats"][k];metrics[k]+=sums[k]
        assert sums["max_lane"]==pf["stats"]["max_simultaneous_lane_records"];metrics["max_lane"]=max(metrics["max_lane"],sums["max_lane"])
        if b:assert sums["unaffected"]==pf["stats"]["fully_unaffected_backing_pixels"] and sums["constant_unaffected"]==pf["stats"]["exact_constant_unaffected_backing_pixels"]
        metrics["unaffected_pixels"]+=sums["unaffected"]
        path=out/fr["file"];assert path.stat().st_size==fr["bytes"] and sha(path)==fr["sha256"]
        with exr.File(str(path),separate_channels=True) as f:
            head=f.header();c=f.channels();assert head["kimoDeepSpatialProfile"]==MODEL and head["kimoDeepSpatialGridId"]==grid_id(i)
            assert set(c)==set(vals[0]);native={n:v.pixels.copy() for n,v in c.items()}
            assert all(v.type()==exr.FLOAT and v.pLinear==(n.startswith("spatial.T") or n.startswith("abs.")) for n,v in c.items())
        hsh=hashlib.sha256()
        for y in range(h):
            for s in sorted(native):hsh.update(native[s][y].astype("<f4").tobytes())
        assert hsh.hexdigest()==pf["native_float_scanline_planes_f32le_sha256"]
        for name,v in native.items():compare(v,np.array([x[name] for x in vals],np.float32).reshape(h,w),"utility")
        for k in "RGBA":
            error=float(np.max(abs(native["spatial.T"+k].astype(np.float64)+sum(native[f"abs.{n}.{k}"].astype(np.float64) for n in LAYERS)-1.)))
            assert error<=2e-7;metrics["max_stored_absorption_closure_error"]=max(metrics["max_stored_absorption_closure_error"],error)
        if b:
            result=read_beauty(out/"beauty"/fr["file"]);compare(result,np.array(pics,np.float32).reshape(h,w,4),"beauty")
            pictures.append(result);unaffected_masks.append(np.array(outside,bool).reshape(h,w))
            if diagnostic:naive_pics.append(np.array(bad,np.float32).reshape(h,w,4))
    assert metrics["original_samples"]==p["aggregate_original_samples"] and metrics["active_mask_lane_records"]==p["aggregate_active_mask_lane_records"]
    return metrics,pictures,naive_pics,unaffected_masks
def sdk_facility(path,sources,order):
    handles=[];parts=[]
    for n in order:
        f=exr.File(str(sources[n]),separate_channels=True);handles.append(f);h=dict(f.header());h.pop("name",None)
        parts.append(exr.Part(h,{k:exr.Channel(k,v.pixels.copy(),1,1,v.pLinear) for k,v in f.channels().items()},n))
    exr.File(parts).write(str(path))
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[{n:FIX/f"{n}-{i}.exr" for n in LAYERS} for i in range(2)];backs=[FIX/f"back-{i}.exr" for i in range(2)]
    prior={p:sha(p) for p in [*backs,*[p for r in src for p in r.values()]]}
    dest=out/"native-spatial";q=request(src,backs,dest);r=call(TOOL,**q);metrics,pictures,naive,outside=check(r,dest,src,backs)
    with exr.File(str(dest/"frame_00001001.exr"),separate_channels=True) as f:
        ch=f.channels()
        assert ch["spatial.TR"].pixels[0,0]==.5 and ch["spatial.TR"].pixels[0,1]==0.
        assert ch["spatial.LR"].pixels[0,3]==1./16 and ch["spatial.LG"].pixels[0,3]==-.5/16
        assert pictures[0][0,0,0]==.625 and naive[0][0,0,0]!=pictures[0][0,0,0]
        assert pictures[0][0,5,0].view(np.uint32)==0x80000000
    # Independently collapse the same half-coverage original masks to
    # effective whole-pixel alpha and prove the incorrect shared residual.
    for px in (0,1):
        original_rows=[original(src[0][n],n)[0][px] for n in LAYERS]
        flat=tuple((rr[0],rr[1],rr[2],*[v*m.bit_count()/16 for v in rr[3:]]) for rows in original_rows for m,rr in rows)
        assert solve(flat)[1][0]==D(".25")
    # Utility-only exact same native optical word files; genuine externally
    # authored mixed standard multipart originals selected by physical part.
    u=out/"utility-only";ur=call(TOOL,**request(src,[None,None],u));um,_,_,_=check(ur,u,src,[None,None])
    assert not (u/"beauty").exists() and all((u/p.name).read_bytes()==p.read_bytes() for p in dest.glob("*.exr"))
    order=("Veil","Flare","Core");mp=[]
    for i,x in enumerate(src):p=out/f"facility-{i}.exr";sdk_facility(p,x,order);mp.append({n:p for n in LAYERS})
    mpdest=out/"multipart";mpr=call(TOOL,**request(mp,backs,mpdest,parts=order));mm,_,_,_=check(mpr,mpdest,mp,backs,parts=order)
    assert all((mpdest/p.name).read_bytes()==p.read_bytes() for p in dest.glob("*.exr"))
    assert all((mpdest/"beauty"/p.name).read_bytes()==p.read_bytes() for p in (dest/"beauty").glob("*.exr"))
    # An absorption-only holdout may carry an explicit native RGB triple,
    # but only when every original RGB word is numerically zero. This native
    # optical route must agree with the independently authored no-RGB holdout.
    explicit=[]
    for i,s0 in enumerate(src):
        p0=out/f"Veil-zero-{i}.exr";author(p0,[z.get("Veil",[]) for z in fixture(i)],"Veil",i,zero_rgb=True)
        row=dict(s0);row["Veil"]=p0
        # Preserve original actual record order from the normal fixture.
        if i:author(p0,[list(reversed(z.get("Veil",[]))) for z in fixture(i)],"Veil",i,zero_rgb=True)
        explicit.append(row)
    zero_dest=out/"explicit-zero-holdout";zr=call(TOOL,**request(explicit,backs,zero_dest));zm,_,_,_=check(zr,zero_dest,explicit,backs)
    assert all((zero_dest/p.name).read_bytes()==p.read_bytes() for p in dest.glob("*.exr")) and all((zero_dest/"beauty"/p.name).read_bytes()==p.read_bytes() for p in (dest/"beauty").glob("*.exr"))
    project=call("get_project");history=call("history_list");saved={p:sha(p) for p in dest.rglob("*") if p.is_file()};neg=[]
    def refuse(label,args,needle):
        try:call(TOOL,**args)
        except RuntimeError as e:assert any(s in str(e) for s in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(args["output_dir"])!=dest:assert not Path(args["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
        neg.append(label)
    refuse("no-clobber",q,"destination exists")
    for name,needle,edit in [
        ("wrong-grid-model","original unaveraged optics",lambda q:q.update(spatial_grid_model="guessed_mask")),
        ("wrong-unaveraged-contract","original unaveraged optics",lambda q:q.update(coverage_contract="averaged_alpha")),
        ("wrong-grid-id","grid identity/model",lambda q:q["frames"][0].update(camera_sample_grid_id="0"*64)),
        ("stale-mask-source","SHA256",lambda q:q["frames"][1]["sources"][0].update(sha256="0"*64)),
        ("stale-backing","SHA256",lambda q:q["frames"][1]["opaque_background"].update(sha256="0"*64)),
        ("missing-backing","all or no reviewed opaque backgrounds",lambda q:q["frames"][1].pop("opaque_background")),
        ("reused-frame-original","duplicate original source path reused across frames",lambda q:q["frames"][1]["sources"][0].update(source_path=q["frames"][0]["sources"][0]["source_path"])),
    ]:
        args=request(src,backs,out/name);edit(args);refuse(name,args,needle)
    if os.name=="posix":
        # Both canonical names look independent and carry byte-identical
        # legitimate originally tagged beauty data, but are one physical
        # original file. Counting both would duplicate its optical samples.
        alias=out/"physical-beauty-alias.exr";os.link(src[0]["Core"],alias)
        assert alias.resolve()!=src[0]["Core"].resolve() and os.stat(alias).st_dev==os.stat(src[0]["Core"]).st_dev and os.stat(alias).st_ino==os.stat(src[0]["Core"]).st_ino
        s=[dict(x) for x in src];s[0]["Flare"]=alias
        refuse("same-physical-original-hardlink",request(s,backs,out/"hardlink-refused"),"same physical original file reused")
    args=request(mp,backs,out/"wrong-multipart-name",parts=order);args["frames"][0]["sources"][0]["source_part_name"]="Wrong"
    refuse("wrong-multipart-part-name",args,"part name does not match")
    for name,needle in [
       ("zero-mask","nonzero low 16 bits"),
       ("high-mask-bit","nonzero low 16 bits"),
       ("mask-not-uint","distinct native UINT data"),
       ("mask-color-flag","distinct native UINT data"),
       ("preaveraged-role","per-lane unaveraged contract"),
       ("wrong-original-clock","frame/clock marker contradicts"),
       ("missing-original-clock","physically declared native"),
       ("unknown-original-id","undeclared original native ID"),
       ("invalid-original-opacity","component/general opacity outside"),
    ]:
        bad=out/(name+".exr")
        with exr.File(str(src[0]["Core"]),separate_channels=True) as f:
            h0=f.header();ch=f.channels()
            if name=="zero-mask":ch[MASK].pixels.flat[0][0]=0
            elif name=="high-mask-bit":ch[MASK].pixels.flat[0][0]=0x10000
            elif name=="mask-not-uint":
                a=ch[MASK].pixels.copy()
                for j,v0 in enumerate(a.flat):
                    if v0 is not None:a.flat[j]=v0.astype(np.float32)
                ch[MASK]=exr.Channel(MASK,a,1,1,True)
            elif name=="mask-color-flag":ch[MASK]=exr.Channel(MASK,ch[MASK].pixels,1,1,False)
            elif name=="preaveraged-role":h0["kimoDeepSpatialContract"]="already_averaged_alpha"
            elif name=="wrong-original-clock":h0["kimoPlateFrame"]+=1
            elif name=="missing-original-clock":del h0["framesPerSecond"]
            elif name=="unknown-original-id":ch["objectid1"].pixels.flat[0][0]=np.uint32(12345)
            else:ch["AR"].pixels.flat[0][0]=np.float32(1.25)
            exr.File(h0,ch).write(str(bad))
        s=[dict(v) for v in src];s[0]["Core"]=bad;refuse(name,request(s,backs,out/name),needle)
    for name,needle in [
       ("wrong-backing-role","grid/model/opaque role contract"),
       ("wrong-backing-clock","original frame/rate clock"),
       ("nonopaque-backing-lane","exact opaque alpha"),
       ("backing-wrong-color-basis","color basis disagrees"),
       ("compressed-backing", "uncompressed increasing-Y"),
       ("nonfinite-backing-lane","finite RGB"),
    ]:
        bad=out/(name+".exr")
        with exr.File(str(backs[1]),separate_channels=True) as f:
            h0=f.header();ch=f.channels()
            if name=="wrong-backing-role":h0["kimoDeepSpatialRole"]="ordinary_low_resolution"
            elif name=="wrong-backing-clock":h0["kimoPlateFrame"]+=1
            elif name=="nonopaque-backing-lane":ch["A"].pixels[-1,-1]=.5
            elif name=="backing-wrong-color-basis":h0["colorInteropID"]="lin_rec2020_scene"
            elif name=="compressed-backing":h0["compression"]=exr.ZIPS_COMPRESSION
            else:ch["G"].pixels[-1,-1]=np.float32(np.inf)
            exr.File(h0,ch).write(str(bad))
        refuse(name,request(src,[backs[0],bad],out/name),needle)
    bad=out/"lowres-backing.exr";backing_author(bad,np.zeros((H,W,3),np.float32),0)
    refuse("lowres-backing",request(src,[bad,backs[1]],out/"lowres-backing"),("full origin-zero registered raster","exact registered chromatic color/raster"))
    bad=out/"emitting-holdout.exr";g=[v.get("Veil",[]) for v in fixture(0)];g=[list(x) for x in g]
    # Alter an admitted absorption-only original into explicit emitted RGB:
    # zero-RGB holdouts are supported, genuinely emitting ones refused.
    lane=g[2][0];g[2][0]=(*lane[:6],.125,*lane[7:])
    author(bad,g,"Veil",0,zero_rgb=True);s=[dict(v) for v in src];s[0]["Veil"]=bad
    refuse("emitting-holdout",request(s,backs,out/"emitting-holdout"),"nonzero emission refused")
    # Each separate original row is legal, but active masks can make
    # their combined single micro-ray exceed the optical record limit.
    crowded={}
    for n in LAYERS:
        p0=out/f"crowd-{n}.exr";count=4096 if n!="Veil" else 1
        author(p0,[[rec(2.,2.,(0.,)*4,(0.,)*3,0,1) for _ in range(count)]]+[[]]*(W*H-1),n,0)
        crowded[n]=p0
    refuse("combined-micro-ray-record-bound",request([crowded],[backs[0]],out/"combined-bound"),"combined original per-micro-ray sample limit")
    assert all(sha(p)==h for p,h in (prior|saved).items())
    metrics.update(sdk=exr.__version__,exact_same_disjoint_masks=True,exact_signed_hdr_average=True,exact_constant_signed_backing=True,external_multipart_utility_exact=mm["utility_exact"],external_multipart_roundtrip_bytes_exact=True,utility_only_exact_words=um["utility_exact"],explicit_zero_holdout_matches=zm["utility_exact"],analytic_same_mask_residual=.5,analytic_disjoint_mask_residual=0.,analytic_naive_residual=.25,refusals=neg)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

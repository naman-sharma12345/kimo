#!/usr/bin/env python3
"""Official SDK original light-space deep shadow and camera deep receiver.
Independent 200-digit partial ray optical transmission and exact native
component group/beauty edit, complete original and reopened raw sample words.
"""
import argparse,hashlib,json,sys,tempfile
from decimal import Decimal as D,localcontext
from fractions import Fraction
from functools import lru_cache
from pathlib import Path
import numpy as np
import OpenEXR as exr
from chromatic_object_grade_reference import ROOT,FIRST,RATE,rec,write
from chromatic_finish_reference import COLOR,PROFILE,write_background,read_rgb
from deep_delivery_reference import load,proof,bits,dtype,raw_attrs,sha
from chromatic_density_reference import selection_ids,selected_mask
from chromatic_depth_bands_reference import round_native
from chromatic_light_group_shot_reference import BASE,projection,finish

TOOL="transfer_verified_chromatic_deep_shadow_sequence"
MODEL="reviewed_native_deep_light_space_shadow_transfer_v1"
RAY="orthographic_directional_texel_center_dyadic_65536_v1"
CONTRACT="reviewed_unshadowed_selected_direct_light_group_in_beauty"
APPLIED="reviewed_applied_native_deep_shadow_direct_light_group_in_beauty"
PROJECTION=hashlib.sha256(b"controlled independently calibrated orthographic directional source texel center and positive scene unit depth").hexdigest()
UNITS="scene_units"
W,H,MW,MH=8,2,4,4
SELECT=[dict(asset="hero",material="red")]
GROUPS=("fill","key")
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/light_space_shadow"
MAP_CHANNELS=("Z","ZBack","AR","AG","AB","A")
def tags(role,i):
    t=dict(kimoLightSpaceProjectionId=PROJECTION,kimoLightSpaceDepthUnits=UNITS,kimoLightSpaceRayModel=RAY,kimoLightSpaceRole=role,
        kimoPlateFrame=FIRST+i,kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=Fraction(RATE["num"],RATE["den"]))
    if role=="unshadowed_direct_light_receiver":t.update(kimoLightSpaceGroup="key",kimoLightSpaceContributionContract=CONTRACT)
    return t
def blocker(z,b,a):return (z,b,*a)
def map_author(path,grid,i=0,w=MW,h=MH,explicit_zero_rgb=False):
    names=MAP_CHANNELS+tuple("RGB" if explicit_zero_rgb else "")
    arr={n:np.empty((h,w),object) for n in names}
    for j,row in enumerate(grid):
        for k,n in enumerate(names):
            arr[n].flat[j]=None if not row else np.array([r[k] if k<6 else 0. for r in row],np.float16 if n=="ZBack" and i%2 else np.float32)
    hd=dict(COLOR,type=exr.deeptile if i%2 else exr.deepscanline,compression=exr.ZIPS_COMPRESSION if i%2 else exr.NO_COMPRESSION,
        kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated",**tags("absorption_only_shadow_map",i))
    if i%2:
        tile=exr.TileDescription();tile.xSize=min(64,w);tile.ySize=min(32,h);tile.mode=exr.ONE_LEVEL;hd["tiles"]=tile
    exr.File(hd,{n:exr.Channel(n,v,1,1,n not in "RGB") for n,v in arr.items()}).write(str(path))
def camera_record(z,b,a,rgb,id_,coords,key,fill=(0.,0.,0.)):
    return rec(z,b,a,rgb,id_),tuple(coords),tuple(key),tuple(fill)
def receiver_author(path,grid,i=0,w=W,h=H):
    with tempfile.TemporaryDirectory() as d:
        base=Path(d)/"base.exr";write(base,[[r[0] for r in p] for p in grid],w,h,i,extra=tags("unshadowed_direct_light_receiver",i))
        with exr.File(str(base),separate_channels=True) as f:
            h_=f.header();ch=f.channels()
            for prefix,letters,which,data in [("light","UVZ",1,True),("key","RGB",2,False),("fill","RGB",3,False)]:
                for k,n in enumerate(letters):
                    a=np.empty((h,w),object)
                    for p,row in enumerate(grid):a.flat[p]=np.array([r[which][k] for r in row],np.float32) if row else None
                    name=f"{prefix}.{n}";ch[name]=exr.Channel(name,a,1,1,data)
            exr.File(h_,ch).write(str(path))
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    opaque=(1.,)*4;clear=(0.,)*4;near=1.-2.**-24;tiny=2.**-75;big=2.**75
    maps=[
        [blocker(1,1,(tiny,0.,0.,.25))], # true thin attenuation even though T rounds to one
        [blocker(z,z,(near,0.,0.,.5)) for z in (1,2,3)], # finite T=2^-72 residual
        [blocker(4,4,opaque),blocker(5,5,opaque)], # exact tie and behind receiver
        [blocker(1,5,(.75,.36,.125,.5)),blocker(3,7,(.5,.875,.2,.25)),blocker(6,8,opaque)],
        [blocker(1,3,(1.,0.,.5,.25))],
        [blocker(2,5,(.125,.625,.875,.5)),blocker(1,1,(.5,0.,.25,.75))],
        [blocker(1,1,(.5,.75,0.,.5)),blocker(5,5,opaque)],
        [],
        [blocker(2,2,(.125,.75,.25,.875))],[],[],[],
        [blocker(1,3,(.25,.5,.75,.125))],[],[],[],
    ]
    cases=[
        [camera_record(2,2,opaque,(1.,-.125,.5),0,(0.,0.,2.),(big,.25,.5),(.125,-.25,.375))],
        [camera_record(2,2,opaque,(big,.75,-.5),0,(1.,0.,4.),(big,.25,-.5))],
        [camera_record(2,2,(.5,.25,.75,.125),(-0.,.125,-0.),0,(2.,0.,4.),(-0.,.25,-0.))],
        [camera_record(2,2,opaque,(1.5,.25,-.125),0,(3.,0.,4.),(1.25,.5,-.25)),
         camera_record(1,2,(.25,.5,.75,.25),(.125,.5,.25),1,(3.,0.,4.),(.25,.125,.25),(.5,.25,.125))],
        [camera_record(2,2,opaque,(.25,.5,.75),0,(0.,1.,1.),(.25,.5,.75)),
         camera_record(3,3,clear,(.5,.75,1.),0,(0.,1.,2.),(.5,.75,1.))],
        [camera_record(1,1,opaque,(1.5,-.75,.25),0,(.5,.5,2.5),(1.,-.5,.5)),camera_record(2,2,opaque,(.25,.125,.25),1,(1.25,1.75,4.),(.5,.25,.125))],
        [camera_record(1,1,(.125,.25,.5,.75),(.125,.5,-.25),0,(1.25,1.75,4.),(.25,.5,-.25),(.125,.25,0.)),
         camera_record(3,3,opaque,(-0.,-0.,.125),0,(1.25,1.75,4.),(-0.,0.,-0.))],
        [camera_record(2,2,opaque,(-0.,.25,-0.),0,(3.,3.,5.),(.125,-.25,.125))],
    ]
    for i in range(2):
        # Same original calibrated light basis and stable receiver ID namespace.
        # All actual map rays, including unqueried rays, remain audited.
        map_author(folder/f"map-{i}.exr",maps,i,explicit_zero_rgb=bool(i))
        grid=[cases[(j+i)%len(cases)] for j in range(W*H)]
        receiver_author(folder/f"receiver-{i}.exr",grid,i)
def request(receivers,maps,out,w=W,h=H,mw=MW,mh=MH):
    return dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,association="component_associated_scene_linear",
        overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",id_channel="objectid0",id_high_channel="objectid1",selection=SELECT,
        shadow_width=mw,shadow_height=mh,light_projection_id=PROJECTION,light_depth_units=UNITS,light_ray_model=RAY,direct_light_group="key",direct_light_contract=CONTRACT,
        recorded_light_groups=list(reversed(GROUPS)),compression="zips",frames=[dict(frame=FIRST+i,source_path=str(p),bytes=p.stat().st_size,sha256=sha(p),
            shadow_map=dict(source_path=str(s),bytes=s.stat().st_size,sha256=sha(s))) for i,(p,s) in enumerate(zip(receivers,maps,strict=True))])
def load_map(path):
    with exr.File(str(path),separate_channels=True) as f:
        assert f.header()["kimoLightSpaceRole"]=="absorption_only_shadow_map";c=f.channels()
        spec={n:(v.type(),v.pLinear,v.xSampling,v.ySampling) for n,v in c.items()};vals={n:v.pixels.copy() for n,v in c.items()}
    h,w=vals["A"].shape;rows=[];counts=hashlib.sha256();planes={n:hashlib.sha256() for n in spec};total=0
    for i,alpha in enumerate(vals["A"].flat):
        n=0 if alpha is None else len(alpha);counts.update(int(n).to_bytes(4,"little"));total+=n
        if n:
            for k,p in planes.items():p.update(bits(vals[k].flat[i],spec[k][0]))
        rows.append([tuple(float(vals[k].flat[i][j]) for k in MAP_CHANNELS) for j in range(n)])
    empty=hashlib.sha256(b"").hexdigest()
    audit=dict(pixel_sample_counts_u32le_sha256=counts.hexdigest(),native_planes_sha256={n:p.hexdigest() for n,p in planes.items()},
        selected_rgb_bytes_sha256=empty,unselected_rgb_bytes_sha256=empty,sample_records=total,selected_records=0)
    return w,h,rows,audit
def receiver_proof(spec,a,ids):
    p=proof(spec,a,ids);sel=hashlib.sha256();other=hashlib.sha256()
    for i,v in enumerate(a["A"].flat):
        if v is None:continue
        pick=selected_mask(a,i,ids)
        for j,s in enumerate(pick):
            h=sel if s else other
            for n in GROUPS:
                for c in "RGB":h.update(bits(a[f"{n}.{c}"].flat[i][j],exr.FLOAT))
    p.update(selected_group_rgb_bytes_sha256=sel.hexdigest(),unselected_group_rgb_bytes_sha256=other.hexdigest());return p
@lru_cache(maxsize=131072)
def transmission(rows,z):
    # Independent original record optical transmission product; exact full
    # point/endpoint factors, 200-digit fractional homogeneous volume power.
    with localcontext() as ctx:
        ctx.prec=200
        t=[D(1)]*4;zr=D(z)
        for a in rows:
            front,back=map(D,a[:2])
            if front>=zr:continue
            fraction=D(1) if front==back or back<=zr else (zr-front)/(back-front)
            for k,v in enumerate(a[2:]):
                if v==1.:t[k]=D(0)
                elif v!=0.:
                    rho=D(1)-D(v)
                    t[k]*=rho if fraction==1 else (rho.ln()*fraction).exp()
        return tuple(t)
def transfer(map_,u,v,z):
    w,h,rows,_=map_
    with localcontext() as ctx:
        ctx.prec=200
        x=int(u);y=int(v);fx=D(u)-x;fy=D(v)-y;out=[D(0)]*4
        for dx,wx in [(0,D(1)-fx),(1,fx)]:
            for dy,wy in [(0,D(1)-fy),(1,fy)]:
                if wx==0 or wy==0:continue
                assert x+dx<w and y+dy<h
                t=transmission(tuple(rows[(y+dy)*w+x+dx]),z)
                for k,r in enumerate(t):out[k]+=wx*wy*r
        return tuple(out)
def rounded(x):return round_native(Fraction(x)) if x else np.float32(0.)
def transform(receiver,map_):
    spec,a,_=load(receiver);ids=selection_ids(receiver,SELECT);original=receiver_proof(spec,a,ids);changed={n:v.copy() for n,v in a.items()}
    transfer_hash=hashlib.sha256();nonsame=exact_unshadowed=zero_group=unchanged_rounded=0
    # Copy actual sample word arrays for selected channels only, leaving
    # original SDK source buffers immutable for independent comparison.
    for i,alpha in enumerate(a["A"].flat):
        if alpha is None:continue
        selected=selected_mask(a,i,ids)
        for name in (*"RGB",*(f"key.{c}" for c in "RGB")):changed[name].flat[i]=a[name].flat[i].copy()
        for j,picked in enumerate(selected):
            if not picked:continue
            t=transfer(map_,*(float(a["light."+c].flat[i][j]) for c in "UVZ"))
            exact_unshadowed+=int(all(v==1 for v in t[:3]))
            zero_group+=int(all(a[f"key.{c}"].flat[i][j]==0. for c in "RGB"))
            prior_nonsame=nonsame
            with localcontext() as ctx:
                ctx.prec=200
                for v in t:transfer_hash.update(rounded(v).tobytes());transfer_hash.update(rounded(1-v).tobytes())
                for k,c in enumerate("RGB"):
                    g=a[f"key.{c}"].flat[i][j];b=a[c].flat[i][j]
                    if g==0. or t[k]==1:continue
                    exact=D(float(g))*t[k]
                    newg=rounded(exact);newb=rounded(D(float(b))+exact-D(float(g)))
                    changed[f"key.{c}"].flat[i][j]=newg;changed[c].flat[i][j]=newb
                    nonsame+=int(newg.view(np.uint32)!=g.view(np.uint32))+int(newb.view(np.uint32)!=b.view(np.uint32))
                unchanged_rounded+=int(prior_nonsame==nonsame)
    return spec,a,ids,original,changed,transfer_hash.hexdigest(),nonsame,dict(exact_rgb_unshadowed_samples=exact_unshadowed,zero_original_direct_group_samples=zero_group,selected_samples_with_unchanged_rounded_words=unchanged_rounded)
def check(r,out,receivers,maps):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert m==r["package"]["manifest"] and p==r["proof"] and p["model"]==MODEL
    for n in ("manifest","provenance"):assert sha(out/(n+".json"))==r["package"][n+"_sha256"]
    metrics=dict(original_receiver_samples=0,original_shadow_samples=0,native_words=0,native_exact=0,raw_untouched_words=0,changed_original_words=0,max_ulps=0,selected_transfer_word_hash_exact_frames=0)
    outpaths=[];actuals=[]
    for src,sm,j,f in zip(receivers,maps,m["frames"],p["frames"],strict=True):
        native_map=load_map(sm);assert native_map[-1]==f["shadow_original_raw"];metrics["original_shadow_samples"]+=native_map[-1]["sample_records"]
        spec,orig,ids,before,want,th,nchange,expected_stats=transform(src,native_map)
        dst=out/j["file"];assert sha(dst)==j["sha256"] and dst.stat().st_size==j["bytes"]
        outspec,got,_=load(dst);actual=receiver_proof(outspec,got,ids)
        assert spec==outspec and before==f["original_raw"] and actual==f["expected_edited_raw"]==f["reopened_edited_raw"]
        metrics["original_receiver_samples"]+=before["sample_records"]
        metrics["selected_transfer_word_hash_exact_frames"]+=int(th==f["selected_light_transfer_and_loss_rgba_f32le_sha256"])
        assert nchange==f["stats"]["changed_receiver_rgb_words"]+f["stats"]["changed_group_rgb_words"],(nchange,f["stats"])
        assert all(f["stats"][k]==v for k,v in expected_stats.items()),(expected_stats,f["stats"])
        attrs=raw_attrs(src);outattrs=raw_attrs(dst)
        for k in (b"channels",b"idManifest",b"chromaticities",b"colorInteropID",b"whiteLuminance",b"adoptedNeutral",b"framesPerSecond",b"kimoAlphaMode",b"kimoDeepChromatic",b"kimoPlateFrame",b"kimoPlateRateNum",b"kimoPlateRateDen",b"kimoLightSpaceProjectionId",b"kimoLightSpaceDepthUnits",b"kimoLightSpaceRayModel",b"kimoLightSpaceGroup"):
            if k in attrs:assert attrs[k]==outattrs[k],k
        assert outattrs[b"kimoLightSpaceRole"][1]==b"shadow_applied_direct_light_receiver" and outattrs[b"kimoLightSpaceContributionContract"][1].decode()==APPLIED
        assert hashlib.sha256(attrs[b"idManifest"][1]).hexdigest()==f["id_manifest_original_compressed_attribute_sha256"]
        for i,alpha in enumerate(orig["A"].flat):
            if alpha is None:
                assert all(got[k].flat[i] is None for k in spec);continue
            pick=selected_mask(orig,i,ids)
            for n,ty in spec.items():
                aa=want[n].flat[i];bb=got[n].flat[i];oo=orig[n].flat[i]
                untouched=n not in (*"RGB",*(f"key.{c}" for c in "RGB"))
                if untouched:assert bits(aa,ty[0])==bits(bb,ty[0])==bits(oo,ty[0]);metrics["raw_untouched_words"]+=len(aa)
                else:
                    assert bits(bb[~pick],ty[0])==bits(oo[~pick],ty[0]);metrics["raw_untouched_words"]+=int((~pick).sum())
                    d=np.abs(aa.view(np.uint32).astype(np.int64)-bb.view(np.uint32).astype(np.int64));d[aa==bb]=0
                    assert int(d.max())<=2,(n,int(d.max()),aa[d.argmax()],bb[d.argmax()])
                    metrics["max_ulps"]=max(metrics["max_ulps"],int(d.max()))
                metrics["native_words"]+=len(aa);metrics["native_exact"]+=sum(bits(x,ty[0])==bits(y,ty[0]) for x,y in zip(aa,bb,strict=True))
                metrics["changed_original_words"]+=sum(bits(x,ty[0])!=bits(y,ty[0]) for x,y in zip(oo,bb,strict=True))
        outpaths.append(dst);actuals.append(got)
    assert metrics["original_receiver_samples"]+metrics["original_shadow_samples"]==p["aggregate_original_receiver_and_map_samples"]
    return metrics,outpaths,actuals
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    receivers=[FIX/f"receiver-{i}.exr" for i in range(2)];maps=[FIX/f"map-{i}.exr" for i in range(2)]
    prior={p:sha(p) for p in receivers+maps};dest=out/"native-shadow";q=request(receivers,maps,dest);r=call(TOOL,**q);metrics,edited,a=check(r,dest,receivers,maps)
    assert a[0]["R"].flat[0][0]==0. and a[0]["key.R"].flat[0][0]==np.float32(2.**75)
    assert a[0]["R"].flat[1][0]==8. and a[0]["key.R"].flat[1][0]==8.
    assert a[0]["R"].flat[2][0].view(np.uint32)==0x80000000
    assert metrics["selected_transfer_word_hash_exact_frames"]==2
    proj=call("get_project");hist=call("history_list");neg=[]
    saved={p:sha(p) for p in dest.rglob("*") if p.is_file()}
    def refuse(label,q,needle):
        try:call(TOOL,**q)
        except RuntimeError as e:assert any(n in str(e) for n in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(q["output_dir"])!=dest:assert not Path(q["output_dir"]).exists()
        assert call("get_project")==proj and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
        neg.append(label)
    refuse("no-clobber",q,"destination exists")
    for name,needle,edit in [
        ("wrong-projection","projection/units/role/group contract mismatch",lambda q:q.update(light_projection_id="0"*64)),
        ("wrong-ray-model","orthographic dyadic-65536",lambda q:q.update(light_ray_model="perspective")),
        ("wrong-direct-group","projection/units/role/group contract mismatch",lambda q:q.update(direct_light_group="fill")),
        ("wrong-unshadowed-contract","explicitly unshadowed",lambda q:q.update(direct_light_contract="guess_from_beauty")),
        ("stale-map","SHA256",lambda q:q["frames"][1]["shadow_map"].update(sha256="0"*64)),
        ("cross-time-source","path reused across roles or frames",lambda q:q["frames"][1].update(shadow_map=q["frames"][0]["shadow_map"])),
    ]:
        a=request(receivers,maps,out/name);edit(a);refuse(name,a,needle)
    refuse("already-shadowed-receiver",request(edited,maps,out/"already-shadowed"),"projection/units/role/group contract mismatch")
    for name,src,kind,needle in [
        ("hidden-invalid-map",maps[1],"map","invalid original light-space shadow"),
        ("map-emission",maps[1],"map","absorption-only"),
        ("map-clock",maps[1],"map","clock marker contradicts"),
        ("map-opacity-color-declaration",maps[1],"map","native data pLinear"),
        ("map-rgb-data-declaration",maps[1],"map","optional zero RGB require color"),
        ("receiver-coordinate-color-declaration",receivers[1],"receiver","native FLOAT data"),
        ("off-grid-coordinate",receivers[1],"receiver","dyadic 1/65536"),
        ("out-of-bounds-coordinate",receivers[1],"receiver","dyadic 1/65536"),
        ("selected-volume",receivers[1],"receiver","selected original point-surface"),
    ]:
        bad=out/(name+".exr")
        with exr.File(str(src),separate_channels=True) as f:
            h=f.header();c=f.channels()
            if name=="hidden-invalid-map":c["AR"].pixels.flat[12][0]=1.5
            elif name=="map-emission":c["R"].pixels.flat[12][0]=.25
            elif name=="map-clock":h["kimoPlateFrame"]+=1
            elif name in ("map-opacity-color-declaration","map-rgb-data-declaration","receiver-coordinate-color-declaration"):
                n,flag={"map-opacity-color-declaration":("AR",False),"map-rgb-data-declaration":("R",True),"receiver-coordinate-color-declaration":("light.U",False)}[name]
                old=c[n];c[n]=exr.Channel(n,old.pixels,old.xSampling,old.ySampling,flag)
            else:
                # At frame 1, pixel index 1 is the known selected point
                # (old case 2), stable full native selection tuple.
                if name=="off-grid-coordinate":c["light.U"].pixels.flat[1][0]=np.nextafter(np.float32(.5),np.float32(1.))
                elif name=="out-of-bounds-coordinate":c["light.V"].pixels.flat[1][0]=100.
                else:c["ZBack"].pixels.flat[1][0]=3.
            exr.File(h,c).write(str(bad))
        rr=[receivers[0],bad if kind=="receiver" else receivers[1]]
        mm=[maps[0],bad if kind=="map" else maps[1]]
        refuse(name,request(rr,mm,out/name),needle)
    assert all(sha(p)==h for p,h in (prior|saved).items())
    metrics.update(sdk=exr.__version__,thin_extinction_hdr_exact=True,near_opaque_surviving_hdr_exact=True,exact_point_tie_excluded=True,refusals=neg)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

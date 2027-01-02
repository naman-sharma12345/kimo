#!/usr/bin/env python3
"""External SDK native diffuse material receivers and a reviewed static
reflectance texture. Exact Fraction chart filtering/product and native raw
words, then independent 200-digit joint camera optics over original records."""
import argparse,hashlib,json,struct,sys,tempfile
from fractions import Fraction as F
from pathlib import Path
import numpy as np
import OpenEXR as exr
from deep_object_sequence_reference import ROOT,FIRST,RATE,IDS,manifest,sha,replay
from deep_delivery_reference import bits,dtype,raw_attrs,load
from chromatic_density_reference import selected_mask
from chromatic_object_grade_reference import rec
from chromatic_finish_reference import COLOR,PROFILE,read_rgb
from chromatic_depth_bands_reference import round_native
from deep_asset_patch_reference import optical_finish,optical_rows,controls
TOOL="replace_verified_chromatic_deep_diffuse_texture_sequence"
MODEL="reviewed_native_deep_uv_diffuse_texture_v1"
UV="explicit_texel_center_dyadic_65536_v1"
CONTRACT="reviewed_diagonal_independent_component_diffuse_in_beauty"
APPLIED="reviewed_applied_native_diagonal_diffuse_retexture"
TEX_CONTRACT="reviewed_static_scene_linear_diffuse_reflectance_rgb"
SOURCE_ROLE="original_diffuse_material_receiver"
RESULT_ROLE="retextured_diffuse_material_receiver"
TEX_ROLE="static_linear_diffuse_reflectance_texture"
CHART=hashlib.sha256(b"reviewed original independent renderer material chart texel-center calibration").hexdigest()
SELECT=[dict(asset="hero",material="red")]
SEL={IDS[0]}
EXTRA=("aux.word","fill.R","fill.G","fill.B")
OPT=("Z","ZBack","AR","AG","AB","A","R","G","B")
UVS=("material.U","material.V")
AL=tuple("material.albedo."+c for c in "RGB")
K=tuple("material.response."+c for c in "RGB")
D=tuple("material.diffuse."+c for c in "RGB")
FILL=tuple("fill."+c for c in "RGB")
EDIT=(*"RGB",*AL,*D)
W,H,TW,TH=8,3,4,4
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/diffuse_texture"
BIG=2.**75
TINY=float(np.nextafter(np.float32(0.),np.float32(1.)))
NEXT_HALF=float(np.nextafter(np.float32(.5),np.float32(1.)))
def selected_digest(ids=SEL):
    h=hashlib.sha256(b"kimo-native-deep-material-selection-v1");h.update(b"\2");h.update(struct.pack("<Q",len(ids)))
    for n in sorted(ids):h.update(struct.pack("<Q",n))
    return h.hexdigest()
def texture_tags():
    return dict(kimoDeepMaterialChartId=CHART,kimoDeepMaterialUvModel=UV,kimoDeepMaterialRole=TEX_ROLE,kimoDeepMaterialContract=TEX_CONTRACT)
def receiver_tags(i):
    return dict(kimoDeepMaterialChartId=CHART,kimoDeepMaterialUvModel=UV,kimoDeepMaterialRole=SOURCE_ROLE,kimoDeepMaterialContract=CONTRACT,kimoDeepMaterialSelectionSHA=selected_digest(),
        kimoPlateFrame=FIRST+i,kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=F(RATE["num"],RATE["den"]))
def texture_author(path,rgb,compression=exr.NO_COMPRESSION):
    h=dict(COLOR,type=exr.scanlineimage,compression=compression,**texture_tags())
    exr.File(h,{n:exr.Channel(n,np.ascontiguousarray(rgb[:,:,i],dtype=np.float32),1,1,False) for i,n in enumerate("RGB")}).write(str(path))
def product(a,k):return np.float32(float(np.float32(a))*float(np.float32(k)))
def record(z,b,alpha,beauty,id_,uv,a,k,fill=(0.,0.,0.),salt=0):
    a=tuple(np.float32(v) for v in a);k=tuple(np.float32(v) for v in k)
    d=tuple(product(x,y) for x,y in zip(a,k,strict=True))
    return rec(z,b,alpha,beauty,id_),tuple(uv),a,k,d,tuple(fill),np.uint32(0xdead0000+salt%65536)
def author(path,grid,i=0,w=W,h=H):
    ch={n:np.empty((h,w),object) for n in (*OPT,"objectid0","objectid1",*UVS,*AL,*K,*D,*FILL,"aux.word")}
    def arr(j,n,kind,values):ch[n].flat[j]=np.array(values,kind) if values else None
    for j,row in enumerate(grid):
        for k,n in enumerate(OPT):arr(j,n,np.float16 if n=="ZBack" else np.float32,[r[0][k] for r in row])
        ids=[IDS[r[0][-1]] if r[0][-1] in range(len(IDS)) else r[0][-1] for r in row]
        arr(j,"objectid0",np.uint32,[v&0xffffffff for v in ids]);arr(j,"objectid1",np.uint32,[v>>32 for v in ids])
        for pos,names in [(1,UVS),(2,AL),(3,K),(4,D),(5,FILL)]:
            for v,n in enumerate(names):arr(j,n,np.float32,[r[pos][v] for r in row])
        arr(j,"aux.word",np.uint32,[r[6] for r in row])
    hd=dict(COLOR,type=exr.deeptile if i%2 else exr.deepscanline,compression=exr.ZIPS_COMPRESSION if i%2 else exr.NO_COMPRESSION,kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated",idManifest=manifest(),**receiver_tags(i))
    if i%2:
        t=exr.TileDescription();t.xSize=min(64,w);t.ySize=min(32,h);t.mode=exr.ONE_LEVEL;hd["tiles"]=t
    data={"Z","ZBack","A","AR","AG","AB","objectid0","objectid1","aux.word",*UVS}
    exr.File(hd,{n:exr.Channel(n,v,1,1,n in data) for n,v in ch.items()}).write(str(path))
def original_texture():
    return np.array([[(2.**-72,0.,.25),(2.**-75,.125,.5),(.3,.75,.5),(1.,1.,1.)],
        [(.5,.2,.4),(NEXT_HALF,.7,.6),(.8,.35,.125),(.25,.5,.75)],
        [(.125,.5,.875),(.75,.25,.5),(.33,.66,.99),(.125,.875,.5)],
        [(.25,.125,.5),(.5,.25,.125),(.75,.5,.25),(.1,.2,.3)]],np.float32)
def fixture(i):
    op=(1.,)*4;clear=(0.,)*4;black=(0.,)*3
    cases=[
      # Surviving HDR contribution 2^75 × 2^-72 = 8, even after replacing a
      # huge original group. No prematurely rounded beauty or delta.
      [record(2.,2.,op,(BIG,0.,.125),0,(0.,0.),(1.,0.,.5),(BIG,.25,.25),salt=1)],
      # Original zero albedo, independently recorded nonzero K. Old beauty
      # residual -1 and new stored response +1 cancel exactly.
      [record(2.,2.,op,(-1.,.125,.25),0,(1.,0.),(0.,.25,.125),(BIG,.5,2.),salt=2)],
      # Bilinear midpoint A rounds to .5, but unrounded response difference
      # survives at 2^50 in beauty; stored original AL/D may be same words.
      [record(2.,2.,op,(0.,.25,.125),0,(.5,1.),(.5,.45,.5),(BIG,.5,.5),salt=3)],
      # Actual identity texture with originally rounded D and tiny beauty.
      [record(2.,2.,op,(2.**-60,-0.,-0.),0,(2.,0.),(.3,.75,.5),(.7,-0.,-.25),salt=4)],
      # Original camera volume is unselected, may carry irrelevant chart
      # coordinates; it must remain native unchanged. Simultaneous optical
      # point selection with original overlapping colored transmission.
      [record(2.,5.,(.25,.5,.75,.25),(.125,.5,.25),1,(np.nan,-999.),(-1.,-1.,-1.),(3.,4.,5.),salt=5),
       record(3.,3.,(.5,.25,.75,.5),(.5,.25,-.125),0,(1.25,1.75),(.125,.5,.75),(-.5,1.75,-.75),(.125,.25,.0625),salt=6)],
      [record(1.,1.,op,(.25,.5,.75),1,(np.nan,-100.),(.5,.25,.125),(1.,1.,1.),salt=7),
       record(4.,4.,op,(1.5,.5,-.5),0,(.5,1.5),(.75,.5,.25),(2.,1.,-2.),salt=8)],
      [record(2.,2.,clear,(-0.,2.**-125,-0.),0,(0.,1.),(.5,.2,.4),(-0.,2.**-125,-0.),salt=9)],
      [],]
    rows=[list(cases[(p+i)%8]) for p in range(W*H)]
    return [list(reversed(r)) for r in rows] if i else rows
def generate(out):
    out.mkdir(parents=True,exist_ok=True);texture_author(out/"texture.exr",original_texture())
    for i in range(2):
        author(out/f"receiver-{i}.exr",fixture(i),i)
        bg=np.zeros((H,W,3),np.float32);bg[:]=(.25,.125,.5)
        controls(out,i,W,H,bg)
def request(receivers,tex,out,w=W,h=H,tw=TW,th=TH):
    return dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,association="component_associated_scene_linear",
        overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",id_channel="objectid0",id_high_channel="objectid1",selection=SELECT,
        uv_chart_id=CHART,uv_coordinate_model=UV,diffuse_contract=CONTRACT,native_aov_channels=list(reversed(EXTRA)),compression="zips",
        texture=dict(source_path=str(tex),bytes=tex.stat().st_size,sha256=sha(tex),width=tw,height=th),
        frames=[dict(frame=FIRST+i,source_path=str(p),bytes=p.stat().st_size,sha256=sha(p)) for i,p in enumerate(receivers)])
def texture_load(path):
    with exr.File(str(path),separate_channels=True) as f:
        h=f.header();c=f.channels();assert h["kimoDeepMaterialRole"]==TEX_ROLE and h["kimoDeepMaterialChartId"]==CHART and h["kimoDeepMaterialContract"]==TEX_CONTRACT
        assert set(c)==set("RGB") and all(x.type()==exr.FLOAT and not x.pLinear and x.xSampling==x.ySampling==1 for x in c.values())
        raw={n:x.pixels.copy() for n,x in c.items()}
    a=np.stack([raw[n] for n in "RGB"],-1);assert np.isfinite(a).all() and np.all((a>=0)&(a<=1))
    return a,{n:hashlib.sha256(x.astype("<f4").tobytes()).hexdigest() for n,x in raw.items()}
def proof(spec,a):
    ct=hashlib.sha256();planes={n:hashlib.sha256() for n in spec};yes={n:hashlib.sha256() for n in spec};no={n:hashlib.sha256() for n in spec};total=picks=0
    for i,v in enumerate(a["A"].flat):
        n=0 if v is None else len(v);ct.update(struct.pack("<I",n));total+=n
        if n:
            mask=selected_mask(a,i,SEL);picks+=int(mask.sum())
            for k,ty in spec.items():
                x=a[k].flat[i];planes[k].update(bits(x,ty[0]));yes[k].update(bits(x[mask],ty[0]));no[k].update(bits(x[~mask],ty[0]))
    return dict(pixel_sample_counts_u32le_sha256=ct.hexdigest(),native_planes_sha256={n:h.hexdigest() for n,h in planes.items()},
        selected_native_planes_sha256={n:h.hexdigest() for n,h in yes.items()},unselected_native_planes_sha256={n:h.hexdigest() for n,h in no.items()},sample_records=total,selected_records=picks)
def sample(tex,u,v):
    h,w,_=tex.shape;u=F(float(u));v=F(float(v));x=int(u);y=int(v);fx=u-x;fy=v-y
    assert u*65536==int(u*65536) and v*65536==int(v*65536)
    c=[F(0)]*3;n=0
    for dx,wx in ((0,1-fx),(1,fx)):
        for dy,wy in ((0,1-fy),(1,fy)):
            if wx and wy:
                assert 0<=x+dx<w and 0<=y+dy<h;n+=1
                for k in range(3):c[k]+=wx*wy*F(float(tex[y+dy,x+dx,k]))
    return c,n
def rnd(x):return round_native(x) if x else np.float32(0.)
def transform(path,tex):
    spec,a,_=load(path);after={n:v.copy() for n,v in a.items()};filter_sha=hashlib.sha256()
    stats=dict(selected_samples=0,exact_identity_components=0,zero_original_albedo_nonzero_response_components=0,changed_albedo_words=0,changed_diffuse_words=0,changed_beauty_words=0,nonzero_texture_taps=0)
    for i,v in enumerate(a["A"].flat):
        if v is None:continue
        for name in EDIT:after[name].flat[i]=a[name].flat[i].copy()
        for j,pick in enumerate(selected_mask(a,i,SEL)):
            if not pick:continue
            stats["selected_samples"]+=1
            new,n=sample(tex,*(a[n].flat[i][j] for n in UVS));stats["nonzero_texture_taps"]+=n
            for k,n in enumerate("RGB"):
                old_a=a[AL[k]].flat[i][j];response=a[K[k]].flat[i][j];old_d=a[D[k]].flat[i][j];c=a[n].flat[i][j]
                assert product(old_a,response).view(np.uint32)==old_d.view(np.uint32)
                stats["zero_original_albedo_nonzero_response_components"]+=int(old_a==0 and response!=0)
                qa=rnd(new[k]);filter_sha.update(qa.tobytes())
                if new[k]==F(float(old_a)):
                    stats["exact_identity_components"]+=1;continue
                exact=new[k]*F(float(response));d=rnd(exact) if exact else np.float32(-0. if np.signbit(response) else 0.)
                delta=exact-F(float(old_d));beauty=rnd(F(float(c))+delta) if delta else c
                for name,value,original,stat in ((AL[k],qa,old_a,"changed_albedo_words"),(D[k],d,old_d,"changed_diffuse_words"),(n,beauty,c,"changed_beauty_words")):
                    after[name].flat[i][j]=value;stats[stat]+=int(value.view(np.uint32)!=original.view(np.uint32))
    return spec,a,after,filter_sha.hexdigest(),stats
def check(r,out,receivers,texture):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text());assert m==r["package"]["manifest"] and p==r["proof"] and p["model"]==MODEL
    for n in ("manifest","provenance"):assert sha(out/(n+".json"))==r["package"][n+"_sha256"]
    tex,txproof=texture_load(texture);assert txproof==p["texture_original_rgb_plane_f32le_sha256"] and p["selected_identity_sha256"]==selected_digest()
    metrics=dict(original_samples=0,selected_samples=0,native_words_exact=0,raw_untouched_words=0,actually_changed_words=0,exact_identity_components=0,zero_original_albedo_nonzero_response_components=0,filtered_albedo_hash_exact_frames=0)
    paths=[];old_rows=[];new_rows=[];result=[]
    for src,mf,pf in zip(receivers,m["frames"],p["frames"],strict=True):
        spec,orig,want,fh,stats=transform(src,tex);dst=out/mf["file"]
        assert sha(dst)==mf["sha256"] and dst.stat().st_size==mf["bytes"]
        os,got,_=load(dst);assert os==spec
        original=proof(spec,orig);actual=proof(spec,got);expected=proof(spec,want)
        assert original==pf["original_raw"] and expected==actual==pf["expected_edited_raw"]==pf["reopened_edited_raw"]
        assert stats==pf["stats"] and fh==pf["selected_filtered_albedo_f32le_sha256"]
        assert original["unselected_native_planes_sha256"]==actual["unselected_native_planes_sha256"]
        metrics["original_samples"]+=original["sample_records"];metrics["selected_samples"]+=original["selected_records"]
        for k in ("exact_identity_components","zero_original_albedo_nonzero_response_components"):metrics[k]+=stats[k]
        metrics["filtered_albedo_hash_exact_frames"]+=1
        srca=raw_attrs(src);dsta=raw_attrs(dst)
        for k in (b"channels",b"idManifest",b"chromaticities",b"colorInteropID",b"whiteLuminance",b"adoptedNeutral",b"framesPerSecond",b"kimoAlphaMode",b"kimoDeepChromatic",b"kimoPlateFrame",b"kimoPlateRateNum",b"kimoPlateRateDen",b"kimoDeepMaterialChartId",b"kimoDeepMaterialUvModel",b"kimoDeepMaterialSelectionSHA"):
            if k in srca:assert srca[k]==dsta[k],k
        assert dsta[b"kimoDeepMaterialRole"][1].decode()==RESULT_ROLE and dsta[b"kimoDeepMaterialContract"][1].decode()==APPLIED
        assert hashlib.sha256(srca[b"idManifest"][1]).hexdigest()==pf["id_manifest_original_compressed_attribute_sha256"]
        for i,v in enumerate(orig["A"].flat):
            if v is None:
                assert all(got[k].flat[i] is None for k in spec);continue
            pick=selected_mask(orig,i,SEL)
            for k,ty in spec.items():
                oo=orig[k].flat[i];aa=want[k].flat[i];bb=got[k].flat[i]
                assert bits(aa,ty[0])==bits(bb,ty[0]),(k,i,aa,bb)
                if k not in EDIT:assert bits(oo,ty[0])==bits(bb,ty[0]);metrics["raw_untouched_words"]+=len(v)
                else:
                    assert bits(oo[~pick],ty[0])==bits(bb[~pick],ty[0]);metrics["raw_untouched_words"]+=int((~pick).sum())
                metrics["native_words_exact"]+=len(v);metrics["actually_changed_words"]+=sum(bits(x,ty[0])!=bits(y,ty[0]) for x,y in zip(oo,bb,strict=True))
        paths.append(dst);old_rows.append(optical_rows(orig));new_rows.append(optical_rows(want));result.append(got)
    assert metrics["original_samples"]==p["aggregate_original_receiver_samples"]
    return metrics,paths,old_rows,new_rows,result
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[FIX/f"receiver-{i}.exr" for i in range(2)];tex=FIX/"texture.exr"
    veils=[FIX/f"veil-{i}.exr" for i in range(2)];backs=[FIX/f"back-{i}.exr" for i in range(2)]
    prior={p:sha(p) for p in src+veils+backs+[tex]}
    dest=out/"native-texture";q=request(src,tex,dest);r=call(TOOL,**q);metrics,edited,old,new,got=check(r,dest,src,tex)
    assert got[0]["R"].flat[0][0]==8. and got[0][D[0]].flat[0][0]==8.
    assert got[0]["R"].flat[1][0]==0. and got[0][D[0]].flat[1][0]==1.
    assert got[0]["R"].flat[2][0]==2.**50 and got[0][AL[0]].flat[2][0]==.5
    assert got[0]["R"].flat[3][0]==2.**-60 and got[0]["G"].flat[3][0].view(np.uint32)==0x80000000
    rf,pictures,finish=optical_finish(call,edited,veils,backs,new,out/"native-finish",W,H)
    assert pictures[0][0,0,0]==8. and pictures[0][0,1,0]==0. and pictures[0][0,2,0]==2.**50
    project=call("get_project");hist=call("history_list");saved={p:sha(p) for p in dest.rglob("*") if p.is_file()};neg=[]
    def refuse(name,args,needle):
        try:call(TOOL,**args)
        except RuntimeError as e:assert any(k in str(e) for k in ((needle,) if isinstance(needle,str) else needle)),(name,e)
        else:raise AssertionError(name)
        if Path(args["output_dir"])!=dest:assert not Path(args["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
        neg.append(name)
    refuse("no-clobber",q,"destination exists")
    for name,needle,edit in [
        ("wrong-chart","static texture role/UV chart",lambda q:q.update(uv_chart_id="0"*64)),
        ("wrong-uv-model","dyadic-65536",lambda q:q.update(uv_coordinate_model="normalized_guess")),
        ("wrong-independent-contract","independent original diagonal diffuse",lambda q:q.update(diffuse_contract="estimate_response_from_beauty")),
        ("wrong-selection","full selected identity",lambda q:q.update(selection=[dict(asset="foreground",material="glass")])),
        ("stale-texture","SHA256",lambda q:q["texture"].update(sha256="0"*64)),
        ("wrong-texture-dims","exact full origin-zero",lambda q:q["texture"].update(width=TW+1)),
        ("unbound-aux","requires exactly native",lambda q:q.update(native_aov_channels=list(EXTRA[:-1]))),
        ("reuse-original","distinct absolute original EXR paths",lambda q:q["frames"][1].update(source_path=q["frames"][0]["source_path"])),
    ]:
        args=request(src,tex,out/name);edit(args);refuse(name,args,needle)
    refuse("already-applied",request(edited,tex,out/"applied"),"original independent material role")
    for name,needle in [
        ("unqueried-bad-texture","every texel"),
        ("texture-extra-alpha",("exactly three native RGB","exact native FLOAT RGB color")),
        ("texture-color-declaration","exact native FLOAT RGB color"),
        ("texture-unsupported-compression","uncompressed increasing-Y"),
        ("texture-wrong-static-role","static texture role/UV chart"),
        ("texture-wrong-color-basis","explicit matching native scene-linear color basis"),
    ]:
        bad=out/(name+".exr")
        with exr.File(str(tex),separate_channels=True) as f:
            h=f.header();ch=f.channels()
            if name=="unqueried-bad-texture":ch["R"].pixels[3,3]=np.float32(1.25)
            elif name=="texture-extra-alpha":ch["A"]=exr.Channel("A",np.ones((TH,TW),np.float32),1,1,True)
            elif name=="texture-color-declaration":ch["G"]=exr.Channel("G",ch["G"].pixels,1,1,True)
            elif name=="texture-unsupported-compression":h["compression"]=exr.ZIPS_COMPRESSION
            elif name=="texture-wrong-color-basis":h["colorInteropID"]="lin_rec2020_scene"
            else:h["kimoDeepMaterialRole"]="ordinary_picture"
            exr.File(h,ch).write(str(bad))
        refuse(name,request(src,bad,out/name),needle)
    for name,needle in [
        ("invalid-original-diffuse-consistency","diffuse word contradicts"),
        ("invalid-original-albedo","native material albedo"),
        ("invalid-original-response","nonfinite selected chromatic optical sample"),
        ("selected-camera-volume","selected original point-surface"),
        ("off-grid-chart-coordinate","exact dyadic 1/65536"),
        ("out-of-bounds-chart-coordinate","exact dyadic 1/65536"),
        ("receiver-wrong-chart","UV chart/full selected"),
        ("receiver-wrong-clock","frame/clock marker contradicts"),
        ("receiver-UV-color-declaration","material UV require distinct FLOAT data"),
        ("receiver-nonselected-invalid-optical","component/general opacity"),
        ("receiver-unknown-full-identity","undeclared full identity"),
        ("receiver-missing-physical-clock","physically present native optical/color/frame/clock"),
        ("replacement-beauty-overflow","exceeds finite FLOAT storage"),
    ]:
        bad=out/(name+".exr")
        with exr.File(str(src[0]),separate_channels=True) as f:
            h=f.header();ch=f.channels()
            if name=="invalid-original-diffuse-consistency":ch[D[0]].pixels.flat[0][0]=np.float32(1.)
            elif name=="invalid-original-albedo":ch[AL[0]].pixels.flat[0][0]=np.float32(1.25)
            elif name=="invalid-original-response":ch[K[0]].pixels.flat[0][0]=np.float32(np.inf)
            elif name=="selected-camera-volume":ch["ZBack"].pixels.flat[0][0]=np.float16(3.)
            elif name=="off-grid-chart-coordinate":ch[UVS[0]].pixels.flat[0][0]=np.nextafter(np.float32(.5),np.float32(1.))
            elif name=="out-of-bounds-chart-coordinate":ch[UVS[0]].pixels.flat[0][0]=np.float32(5.)
            elif name=="receiver-wrong-chart":h["kimoDeepMaterialChartId"]="0"*64
            elif name=="receiver-wrong-clock":h["kimoPlateFrame"]+=1
            elif name=="receiver-UV-color-declaration":ch[UVS[0]]=exr.Channel(UVS[0],ch[UVS[0]].pixels,1,1,False)
            elif name=="receiver-unknown-full-identity":ch["objectid1"].pixels.flat[0][0]=np.uint32(12345)
            elif name=="receiver-missing-physical-clock":del h["framesPerSecond"]
            elif name=="replacement-beauty-overflow":
                ch[UVS[0]].pixels.flat[0][0]=np.float32(3.)
                ch[AL[0]].pixels.flat[0][0]=np.float32(0.)
                ch[D[0]].pixels.flat[0][0]=np.float32(0.)
                ch[K[0]].pixels.flat[0][0]=np.finfo(np.float32).max
                ch["R"].pixels.flat[0][0]=np.finfo(np.float32).max
            else:ch["AR"].pixels.flat[4][0]=np.float32(1.25)
            exr.File(h,ch).write(str(bad))
        refuse(name,request([bad,src[1]],tex,out/name),needle)
    assert all(sha(p)==h for p,h in (prior|saved).items())
    metrics.update(sdk=exr.__version__,native_camera_finish=finish,exact_surviving_hdr_8=True,exact_zero_old_albedo_independent_response=True,exact_unrounded_bilinear_midpoint=True,identity_signed_words=True,refusals=neg)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

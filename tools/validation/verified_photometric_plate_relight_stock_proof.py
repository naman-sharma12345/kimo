#!/usr/bin/env python3
"""Native photometric-stereo diffuse plate relighting from independent CC0 derivatives.

The actual licensed stock texture is treated as a known diffuse RGB albedo
under an independently authored spatial normal field, ambient, neutral
training illumination and heldout direction. Actual SDK capture frames
are separate observed inputs to the native solver. Direct known new-light
Lambertian response is the full-output oracle; no photographic sensor
acquisition, reconstructed 3D shape or arbitrary material claim.
"""
import argparse
import copy
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as plate
from verified_mesh_warp_stock_proof import author, PROVENANCE, RATE, sha, sdk_read, sdk_write

TOOL="relight_verified_photometric_plate_sequence"
W,H,N,FIRST=160,96,3,1301
DIRS=np.array([[0.,0.,1.],[.6,0.,.8],[-.6,0.,.8],[0.,.6,.8],[0.,-.6,.8],[.96,0.,.28]],np.float64)
ENERGY=(1.,.8,1.3,1.1,.9,.75)
HELD=np.array([.36,-.48,.8]);HELD_E=1.15
NEW=[dict(direction=[-.96,0.,.28],irradiance=[4.0,2.0,.8]),
     dict(direction=[0.,.8,.6],irradiance=[.35,1.2,2.6]),
     dict(direction=[0.,0.,-1.],irradiance=[40.,40.,40.])]
GATES=dict(min_lit_signal=.001,min_identifiable_albedo=.05,min_lit_cos=.04,min_view_cos=.1,
           max_condition=64.,max_rank_error=3e-6,max_capture_residual=2e-6,max_diffuse_residual=3e-6,
           max_normal_uncertainty=2e-5,max_albedo_uncertainty=2e-5)


def opaque(rgb):
    return np.concatenate((np.asarray(rgb,np.float32),np.ones((*rgb.shape[:-1],1),np.float32)),axis=-1)


def mask(bits):
    return opaque(np.repeat(np.asarray(bits,np.float32)[...,None],3,axis=-1))


def normalized(v):
    return v/np.linalg.norm(v,axis=-1,keepdims=True)


def capture(p,a,n,d,e):
    # Explicit known neutral direct illumination. NumPy vectorized physical
    # oracle, not a fit reconstructed from the engine's measured outputs.
    cosine=np.maximum(np.einsum("...j,j->...",n,normalized(np.asarray(d))),0.)
    return opaque(p[...,:3].astype(np.float64)+a*e*cosine[...,None])


def relight(p,a,n,lights):
    total=np.zeros_like(a,dtype=np.float64)
    for l in lights:
        c=np.maximum(np.einsum("...j,j->...",n,normalized(np.array(l["direction"]))),0.)
        total+=c[...,None]*np.array(l["irradiance"])
    return opaque(p[...,:3].astype(float)+a*total)


def fixture(stock):
    plate.W=W;plate.H=H
    y,x=np.mgrid[:H,:W]
    frames={"ambient":[],"base":[],"repair_region":[],"heldout_capture":[],"heldout_visibility":[]}
    for i in range(len(DIRS)):
        frames[f"training_{i}_capture"]=[];frames[f"training_{i}_visibility"]=[]
    known=[]
    for i in range(N):
        source=plate.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.9+.35*i).astype(float)
        a=(.13+.68*source).astype(np.float32).astype(float)
        p=opaque(np.array([-.036,.028,.045])+source*.07)
        # A measured HDR additive ambient stripe and a channel with
        # exactly zero diffuse response, to check signed/HDR handling.
        glow=(x>=62)&(x<98)&(y>=14)&(y<20)
        p[glow,2]=1.25
        dead=(x>=28)&(x<39)&(y>=64)&(y<71)
        a[dead,0]=0.;p[dead,0]=-.125
        xx=0.62*np.sin(2*np.pi*x/W+i*.35)+.12*(2*y/H-1)
        yy=.48*np.cos(2*np.pi*y/H-i*.22)+.08*(2*x/W-1)
        normals=normalized(np.stack([xx,yy,np.ones_like(xx)],axis=-1))
        base=opaque(source);base[0,0]=[-0.,3.5,-4.,1.]
        active=(x>=8)&(x<W-8)&(y>=8)&(y<H-8)
        frames["ambient"].append(p);frames["base"].append(base);frames["repair_region"].append(mask(active))
        for j,(d,e) in enumerate(zip(DIRS,ENERGY)):
            photo=capture(p,a,normals,d,e);v=np.ones((H,W),np.float32)
            if j==5:
                # Independently authored exclusion near a grazing
                # illumination's unstable positive measurement. Actually
                # back-facing/zero response remains visible and checked.
                cosine=np.einsum("...j,j->...",normals,d)
                v[(cosine>0.)&(cosine<.08)]=0.
            if j==1:
                # Actual foreign foreground in one light capture; explicit
                # independently authored visibility excludes the occlusion.
                occ=(x>=12)&(x<22)&(y>=12)&(y<19)
                photo[occ,1]+=.08;v[occ]=0.
            frames[f"training_{j}_capture"].append(photo)
            frames[f"training_{j}_visibility"].append(mask(v))
        frames["heldout_capture"].append(capture(p,a,normals,HELD,HELD_E))
        frames["heldout_visibility"].append(mask(np.ones((H,W),np.float32)))
        known.append((a,normals))
    return {k:np.stack(v) for k,v in frames.items()},known


def author_roles(root,frames):
    out=root/"reviewed-inputs";out.mkdir();roles={}
    for role,images in frames.items():
        p,decoded,_=author(out/role,list(images),first=FIRST)
        assert np.array_equal(np.stack(decoded).view("u4"),images.view("u4"))
        roles[role]={"directory":str(p.parent),"manifest_sha256":sha(p)}
    return roles


def request(inputs,dest):
    return dict(ambient=inputs["ambient"],
                training=[dict(direction=d.tolist(),irradiance=e,capture=inputs[f"training_{i}_capture"],visibility=inputs[f"training_{i}_visibility"]) for i,(d,e) in enumerate(zip(DIRS,ENERGY))],
                heldout=dict(direction=HELD.tolist(),irradiance=HELD_E,capture=inputs["heldout_capture"],visibility=inputs["heldout_visibility"]),
                base=inputs["base"],repair_region=inputs["repair_region"],new_lights=NEW,dest_dir=str(dest),**GATES)


def read_outputs(d):
    manifest=json.loads((d/"manifest.json").read_text())
    assert manifest["storage"]=="float32" and manifest["alpha"]=="straight" and manifest["rate"]=={"num":RATE[0],"den":RATE[1]}
    rows=[]
    for i,row in enumerate(manifest["frames"]):
        path=d/row["file"];img,h=sdk_read(path)
        assert path.stat().st_size==row["bytes"] and sha(path)==row["sha256"]
        assert h["kimoPlateFrame"]==FIRST+i and h["kimoAlphaMode"]=="straight"
        assert h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1]
        assert np.all(img[:,:,3]==1.)
        rows.append(img)
    return np.stack(rows)


def independent_counts(frames,known,i):
    a,n=known[i];active=frames["repair_region"][i,...,0]==1.
    pos=dark=excl=0
    for j,d in enumerate(DIRS):
        visible=frames[f"training_{j}_visibility"][i,...,0]==1.
        cos=np.einsum("...j,j->...",n,d)
        pos+=int((active&visible&(cos>0.)).sum())
        dark+=int((active&visible&(cos<=0.)).sum())
        excl+=int((active&~visible).sum())
    back=sum(int((active&(np.einsum("...j,j->...",n,normalized(np.asarray(l["direction"])))<=0.)).sum()) for l in NEW)
    return pos,dark,excl,back


def independent_measured_svd(frames,known,i,native):
    # A separate SVD solve over actual measured capture words and known
    # fixture visibility verifies the conditional rounding bound. No
    # native Gram inverse, estimated normal or model coefficient is read.
    a,n=known[i];active=frames["repair_region"][i,...,0]==1.
    p=frames["ambient"][i,...,:3].astype(float)
    subset=np.zeros((H,W),np.uint8)
    for j,d in enumerate(DIRS):
        visible=frames[f"training_{j}_visibility"][i,...,0]==1.
        cos=np.einsum("...j,j->...",n,d)
        subset|=((visible&(cos>0.)).astype(np.uint8)<<j)
    normal=np.zeros((H,W,3));albedo=np.zeros_like(normal);cond=0.
    for bits in np.unique(subset[active]):
        sel=active&(subset==bits);js=[j for j in range(len(DIRS)) if int(bits)&(1<<j)]
        design=np.array([DIRS[j]*ENERGY[j] for j in js])
        # NumPy's SVD pseudoinverse is independent of the native checked
        # Gram/Cholesky route.
        inv=np.linalg.pinv(design)
        gram=design.T@design
        cond=max(cond,float(np.linalg.norm(gram,np.inf)*np.linalg.norm(np.linalg.inv(gram),np.inf)))
        actual=np.stack([frames[f"training_{j}_capture"][i,...,:3][sel].astype(float)-p[sel] for j in js],axis=1)
        gradient=np.einsum("km,nmc->nck",inv,actual)
        fitted=normalized(gradient.sum(axis=1))
        albedo[sel]=np.einsum("nck,nk->nc",gradient,fitted).astype(np.float32).astype(float)
        normal[sel]=normalized(fitted.astype(np.float32).astype(float))
    chord=float(np.max(np.linalg.norm(normal[active]-n[active],axis=-1)))
    alb=float(np.max(np.abs(albedo[active]-a[active])))
    fit=relight(frames["ambient"][i],albedo,normal,NEW)
    fit[~active]=frames["base"][i][~active]
    model_error=float(np.max(np.abs(native.astype(float)-fit)))
    return dict(independent_svd_normal_chord_error=chord,independent_svd_albedo_abs_error=alb,
                independent_svd_condition=cond,independent_svd_vs_native_output_max_error=model_error,
                independent_svd_exact_native_words=int((fit.view("u4")==native.view("u4")).sum()))

def display(img):
    rgb=np.maximum(img[...,:3].astype(float),0.)
    rgb=rgb/(.8+rgb)
    rgb=np.where(rgb<.0031308,12.92*rgb,1.055*np.power(rgb,1/2.4)-.055)
    return Image.fromarray(np.round(255*rgb).astype(np.uint8),"RGB")


def panel(out,frames,actual,known,stats):
    im=Image.new("RGB",(1000,558),"#101923");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    d.text((16,10),"KIMO / Measured diffuse plate relighting",font=title,fill="#e9f4fa")
    d.text((16,44),"Controlled directional captures on licensed stock, independent heldout; novel colored illumination evaluated natively.",font=body,fill="#a9c6d7")
    for i in (0,1):
        y=98+i*220
        a,n=known[i];p=frames["ambient"][i]
        direct=relight(p,a,n,NEW);active=frames["repair_region"][i,...,0]==1.;direct[~active]=frames["base"][i][~active]
        for j,(label,img) in enumerate([("One actual training capture",frames["training_0_capture"][i]),
                                       ("Native newly lit stock plate",actual[i]),("Independent known-light control",direct)]):
            x=15+j*329;d.text((x,y-21),label,font=body,fill="#e7f1f8")
            im.paste(display(img).resize((316,190),Image.Resampling.NEAREST),(x,y))
    d.text((16,536),f"Independent output error {stats['max_rgba_error']:.3g}; exact protected pixels {stats['protected_pixels']:,}. All PNG views use same display rolloff.",font=body,fill="#b0e2d7")
    im.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();frames,known=fixture(stock);inputs=author_roles(out,frames);req=request(inputs,out/"native")
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    refusals={};rows=[]
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,args):
            before=c("get_project");dest=Path(args["dest_dir"]);listing={p.name for p in out.iterdir()}
            old=sha(dest/"manifest.json") if dest.exists() else None
            try:c(TOOL,**args)
            except KimoError as e:
                assert needle in str(e),(label,str(e));refusals[label]=str(e)
            else:raise AssertionError("unexpected success "+label)
            assert c("get_project")==before and {p.name for p in out.iterdir()}==listing
            if old:assert sha(dest/"manifest.json")==old
        def replace_role(arg,label,role,images,first=FIRST):
            m,_,_=author(out/("altered-"+label),list(images),first=first)
            value={"directory":str(m.parent),"manifest_sha256":sha(m)}
            if role.startswith("training_"):
                _,i,k=role.split("_");arg["training"][int(i)][k]=value
            elif role.startswith("heldout_"):arg["heldout"][role.split("_")[1]]=value
            else:arg[role]=value
        def variant(label,role,images,first=FIRST):
            arg=copy.deepcopy(req);arg["dest_dir"]=str(out/("refused-"+label))
            replace_role(arg,label,role,images,first);return arg
        bad=copy.deepcopy(req);bad["ambient"]["manifest_sha256"]="0"*64
        reject("bad_manifest","manifest SHA",bad)
        bad=copy.deepcopy(req);bad["training"][0]["capture"]=bad["ambient"]
        reject("role_alias","different actual canonical",bad)
        reject("duplicate_light_capture","distinct actual ambient/illumination capture words",variant("duplicate","training_1_capture",frames["training_0_capture"]))
        reject("wrong_region_frame","exact same registered",variant("clock","repair_region",frames["repair_region"],FIRST+1))
        bad=copy.deepcopy(req);bad["training"][0]["direction"]=[0.,0.,.8]
        reject("invalid_light_vector","unit direction",bad)
        bad=copy.deepcopy(req);bad["heldout"]["direction"]=bad["training"][0]["direction"]
        reject("nonindependent_light","must be separated",bad)
        bad=copy.deepcopy(req)
        for j,d in enumerate([[0.,0.,1.],[.6,0.,.8],[-.6,0.,.8],[.8,0.,.6],[-.8,0.,.6],[.96,0.,.28]]):bad["training"][j]["direction"]=d
        reject("degenerate_light_rig","rank deficient",bad)
        yy,xx=10,10
        bad=frames["training_1_visibility"].copy();bad[...,0:3]=1.
        # Preserve independently reviewed grazing masks on other roles.
        reject("unmasked_actual_occluder","rank-one diffuse fit mismatch",variant("occluder","training_1_visibility",bad))
        bad=frames["training_0_capture"].copy();bad[0,yy,xx,1]+=.03
        reject("nonlambertian_specular","rank-one diffuse fit mismatch",variant("specular","training_0_capture",bad))
        bad=frames["training_0_capture"].copy();bad[0,yy,xx,0]=frames["ambient"][0,yy,xx,0]-.03
        reject("negative_direct_diffuse","negative direct diffuse",variant("negative","training_0_capture",bad))
        bad=frames["training_0_capture"].copy();bad[0,yy,xx,:3]=frames["ambient"][0,yy,xx,:3]+.0002
        reject("ambiguous_positive_measurement","signal ambiguous",variant("signal","training_0_capture",bad))

        arg=copy.deepcopy(req);arg["dest_dir"]=str(out/"refused-few-lights")
        for j in range(4):
            vis=frames[f"training_{j}_visibility"].copy();vis[0,yy,xx,:3]=0.
            replace_role(arg,f"few-{j}",f"training_{j}_visibility",vis)
        reject("insufficient_lit_support","at least three visible positive",arg)
        arg=copy.deepcopy(req);arg["dest_dir"]=str(out/"refused-dark")
        for j in range(len(DIRS)):
            photo=frames[f"training_{j}_capture"].copy();photo[0,yy,xx]=frames["ambient"][0,yy,xx]
            replace_role(arg,f"dark-{j}",f"training_{j}_capture",photo)
        reject("dark_underidentified","at least three visible positive",arg)
        bad=frames["heldout_visibility"].copy();bad[-1,yy,xx,:3]=0.
        reject("late_heldout_invisible","heldout capture is not visible",variant("holdout-vis","heldout_visibility",bad))
        bad=frames["heldout_capture"].copy();bad[-1,yy,xx]=frames["ambient"][-1,yy,xx]
        reject("late_heldout_dark","heldout must contain resolved positive",variant("holdout-dark","heldout_capture",bad))
        bad=frames["heldout_capture"].copy();bad[-1,yy,xx,0]+=.02
        reject("late_heldout_wrong_response","heldout measured diffuse/capture residual",variant("holdout-resid","heldout_capture",bad))
        # Bright additive ambient makes stored differences too coarse for
        # a valid normal. All altered captures remain genuine finite EXRs.
        arg=copy.deepcopy(req);arg["dest_dir"]=str(out/"refused-underresolved")
        ap=frames["ambient"].copy();ap[0,yy,xx,:3]=65536.
        replace_role(arg,"precision-ambient","ambient",ap)
        nn=np.array([0.,0.,1.]);aa=np.array([.5,.5,.5])
        for j,(d,e) in enumerate(zip(DIRS,ENERGY)):
            v=frames[f"training_{j}_capture"].copy();v[0,yy,xx,:3]=65536.+aa*max(0.,float(d@nn))*e
            replace_role(arg,f"precision-{j}",f"training_{j}_capture",v)
        reject("insufficient_capture_precision","normal capture precision underresolved",arg)
        # Actual weaker independent capture still lit and consistent within
        # deliberately reviewed diffuse residual, but precision alone must
        # reject rather than use poor withheld evidence.
        arg=copy.deepcopy(req);arg["dest_dir"]=str(out/"refused-weak-heldout")
        gain=1./256.
        weak=np.stack([capture(frames["ambient"][i],a,n,HELD,gain) for i,(a,n) in enumerate(known)])
        replace_role(arg,"weak-heldout","heldout_capture",weak);arg["heldout"]["irradiance"]=gain
        arg["min_lit_signal"]=1e-4;arg["max_diffuse_residual"]=.001
        reject("weak_independent_precision","heldout FLOAT32 capture precision underresolved",arg)
        bad=frames["repair_region"].copy();bad[-1,yy,xx,:3]=.5
        reject("late_invalid_mask","binary grayscale visibility/repair",variant("mask","repair_region",bad))
        bad=frames["training_0_visibility"].copy();bad[-1,yy,xx,3]=.5
        reject("late_nonopaque","alpha must be exactly one",variant("alpha","training_0_visibility",bad))
        src=Path(inputs["base"]["directory"])/f"frame_{FIRST+N-1:08d}.exr";old=src.read_bytes();st=src.stat()
        decoy=frames["base"][-1].copy();decoy[2,2,0]+=.125
        try:
            sdk_write(src,decoy,FIRST+N-1);assert src.stat().st_size==st.st_size
            os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns));reject("same_stat_source_substitution","reviewed SHA256",req)
        finally:
            src.write_bytes(old);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
        before=c("get_project");result=c(TOOL,**req);assert result["published"] and c("get_project")==before
        actual=read_outputs(out/"native");assert result["receipt"]["manifest_sha256"]==sha(out/"native"/"manifest.json")
        reject("existing_destination","already exists",req)
        for i,(img,row) in enumerate(zip(actual,result["frame_metrics"])):
            a,n=known[i];active=frames["repair_region"][i,...,0]==1.
            ref=relight(frames["ambient"][i],a,n,NEW);ref[~active]=frames["base"][i][~active]
            err=float(np.abs(img.astype(float)-ref).max())
            assert err<4e-6 and np.array_equal(img[~active].view("u4"),ref[~active].view("u4"))
            pos,dark,excl,back=independent_counts(frames,known,i)
            assert row["positive_training_observations"]==pos and row["dark_training_observations"]==dark and row["excluded_training_observations"]==excl
            assert row["zero_back_facing_new_light_evaluations"]==back
            assert row["protected_exact_pixels"]==int((~active).sum()) and row["active_relit_pixels"]==int(active.sum())
            assert row["min_lit_support"]>=3 and row["min_heldout_lit_cos"]>GATES["min_lit_cos"]
            assert img[active,:3].max()>1. and img[active,:3].min()<0.
            independent=independent_measured_svd(frames,known,i,img)
            assert independent["independent_svd_normal_chord_error"]<=row["max_normal_rounding_uncertainty_chord"]+1e-9
            assert independent["independent_svd_albedo_abs_error"]<=row["max_albedo_rounding_uncertainty"]+1e-9
            assert independent["independent_svd_condition"]<=row["max_directional_condition_bound"]+1e-9
            assert independent["independent_svd_vs_native_output_max_error"]<4e-6
            rows.append(dict(frame=FIRST+i,words=int(ref.size),exact_words=int((img.view("u4")==ref.view("u4")).sum()),max_rgba_error=err,**independent,**row))
        # Replacing the heldout by another actual independent direction
        # must not change any fitted native RGB word.
        alt=np.array([-.36,.48,.8]);e=1.05
        alternate=np.stack([capture(frames["ambient"][i],a,n,alt,e) for i,(a,n) in enumerate(known)])
        arg=variant("different-independent-heldout","heldout_capture",alternate);arg["dest_dir"]=str(out/"different-heldout")
        arg["heldout"]["direction"]=alt.tolist();arg["heldout"]["irradiance"]=e
        assert c(TOOL,**arg)["published"] and np.array_equal(read_outputs(out/"different-heldout").view("u4"),actual.view("u4"))
        # Back-facing high-energy light has physically zero effect; remove it.
        assert c(TOOL,**dict(req,new_lights=NEW[:-1],dest_dir=str(out/"without-backlight")))["published"]
        assert np.array_equal(read_outputs(out/"without-backlight").view("u4"),actual.view("u4"))
        assert c("get_project")==before
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ingest=c("ingest_verified_exr_sequence",directory=str(out/"native"),manifest_sha256=result["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ingest["frames"])==N and c("verify_original_media")["verified"]==N
    stats=dict(words=sum(r["words"] for r in rows),exact_words=sum(r["exact_words"] for r in rows),
               max_rgba_error=max(r["max_rgba_error"] for r in rows),protected_pixels=sum(r["protected_exact_pixels"] for r in rows),
               verified_dark_training_observations=sum(r["dark_training_observations"] for r in rows),
               excluded_training_observations=sum(r["excluded_training_observations"] for r in rows),
               physically_zero_new_light_evaluations=sum(r["zero_back_facing_new_light_evaluations"] for r in rows),
               different_heldout_exact_words=int(actual.size),removed_backlight_exact_words=int(actual.size),
               verified_ingest_frames=N,negative_requests=len(refusals))
    panel(out,frames,actual,known,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,stats=stats,rows=rows,
               native_result=result,refusals=refusals,files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("native_result","files_sha256")},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

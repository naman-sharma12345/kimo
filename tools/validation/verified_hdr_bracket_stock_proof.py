#!/usr/bin/env python3
"""Native HDR bracket reconstruction from independently authored CC0 derivatives.

Actual licensed stock is explicitly interpreted in scene-linear working
light and an HDR range is authored into controlled derivatives. Distinct
linear exposure captures are independently clipped at declared channel
endpoints, including visible and explicitly excluded occluders. An
independent exposure is withheld from fitting. The known original HDR
stock derivative is the direct oracle, not a reimplementation of the fit.
No claim of recovering detail from a single acquired clipped image.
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

TOOL="reconstruct_verified_hdr_bracket_sequence"
W,H,N,FIRST=160,96,3,1101
GAINS=(1.,.5,.125,.0625)
HELDOUT=.09375
BLACK=np.array([.125,.0625,.1875],np.float64)
FLOOR=BLACK-.25
CEILING=BLACK+1.
GATES=dict(min_interior_margin=4e-6,max_capture_residual=5e-7,max_radiance_residual=5e-5,
           max_rounding_radiance_bound=1e-5,max_collar_residual=2e-6)


def opaque(rgb):
    return np.concatenate((np.asarray(rgb,np.float32),np.ones((*rgb.shape[:-1],1),np.float32)),axis=-1)


def mask(bits):
    return opaque(np.repeat(np.asarray(bits,np.float32)[...,None],3,axis=-1))


def capture(truth,gain):
    # Independent direct response from the *known* ground-truth scene.
    return opaque(np.clip(BLACK+gain*truth[...,:3].astype(np.float64),FLOOR,CEILING))


def smooth(x):
    x=np.clip(x,0,1);return x*x*(3-2*x)


def fixture(stock):
    plate.W=W;plate.H=H
    y,x=np.mgrid[:H,:W]
    truth=[];base=[];region=[];training=[[] for _ in GAINS];visibility=[[] for _ in GAINS];heldout=[];heldvis=[]
    for i in range(N):
        src=plate.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.9+.37*i).astype(float)
        # A bright part of the actual moving stock photograph is given a
        # controlled HDR radiometric exposure. No invented acquired RAW:
        # these are independently authored exact bracket observations.
        bg=.78*src+.035
        cx=80+3*i;cy=46
        rr=np.hypot((x-cx)/58.,(y-cy)/30.)
        illumination=1.+6.*(1.-smooth((rr-.52)/.35))
        rgb=bg*illumination[...,None]
        # Authored signed working-light stripe demonstrates lower censoring
        # and independent negative-channel reconstruction.
        signed=(y>=64)&(y<=69)&(x>=45)&(x<=100)
        rgb[signed,0]=-.55-.25*src[signed,0]
        rgb[signed,2]=-.30-.15*src[signed,2]
        rgb=np.rint(rgb*4096)/4096;rgb[rgb==0.]=0.
        t=opaque(rgb)
        truth.append(t)
        active=(x>=8)&(x<W-8)&(y>=8)&(y<H-8)
        region.append(mask(active))
        caps=[capture(t,g) for g in GAINS]
        # The nominal base really has censored detail: normalize exact
        # stored captured codes back to the nominal scene-light gain.
        nominal=opaque(caps[0][...,:3].astype(float)-BLACK)
        nominal[0,0]=[-0.,4.,-3.,1.]  # protected original, not fitted
        base.append(nominal)
        vis=[np.ones((H,W),np.float32) for _ in GAINS]
        # Real content in this training exposure is obstructed by an
        # authored foreground strip. Its explicit reviewed donor mask
        # excludes it; all other exposures still contain actual data.
        occ=(x>=12)&(x<24)&(y>=12)&(y<19)
        caps[1][occ,:3]=[.75,.30,.62];vis[1][occ]=0.
        for j,c in enumerate(caps):
            training[j].append(c);visibility[j].append(mask(vis[j]))
        heldout.append(capture(t,HELDOUT));heldvis.append(mask(np.ones((H,W))))
    images={f"training_{i}_capture":np.stack(c) for i,c in enumerate(training)}
    images.update({f"training_{i}_visibility":np.stack(c) for i,c in enumerate(visibility)})
    images.update(dict(heldout_capture=np.stack(heldout),heldout_visibility=np.stack(heldvis),
                       base=np.stack(base),repair_region=np.stack(region)))
    return images,np.stack(truth)


def write_inputs(out,images):
    root=out/"reviewed-inputs";root.mkdir()
    authored={}
    for role,frames in images.items():
        p,decoded,_=author(root/role,list(frames),first=FIRST)
        assert np.array_equal(np.stack(decoded).view("u4"),frames.view("u4"))
        authored[role]={"directory":str(p.parent),"manifest_sha256":sha(p)}
    return authored


def request(inputs,dest):
    return dict(training=[dict(gain=g,capture=inputs[f"training_{i}_capture"],visibility=inputs[f"training_{i}_visibility"]) for i,g in enumerate(GAINS)],
                heldout=dict(gain=HELDOUT,capture=inputs["heldout_capture"],visibility=inputs["heldout_visibility"]),
                base=inputs["base"],repair_region=inputs["repair_region"],dest_dir=str(dest),
                black=BLACK.tolist(),floor=FLOOR.tolist(),ceiling=CEILING.tolist(),**GATES)


def read_outputs(d):
    m=json.loads((d/"manifest.json").read_text())
    assert m["storage"]=="float32" and m["alpha"]=="straight" and m["rate"]=={"num":RATE[0],"den":RATE[1]}
    images=[]
    for i,row in enumerate(m["frames"]):
        p=d/row["file"];img,head=sdk_read(p)
        assert p.stat().st_size==row["bytes"] and sha(p)==row["sha256"]
        assert head["kimoPlateFrame"]==FIRST+i and head["kimoAlphaMode"]=="straight"
        assert head["kimoPlateRateNum"]==RATE[0] and head["kimoPlateRateDen"]==RATE[1]
        assert np.all(img[:,:,3]==1.)
        images.append(img)
    return np.stack(images)


def independent_counts(images,i):
    active=images["repair_region"][i,...,0]==1.
    vis=[images[f"training_{j}_visibility"][i,...,0]==1. for j in range(len(GAINS))]
    a=[images[f"training_{j}_capture"][i,...,:3] for j in range(len(GAINS))]
    lo=np.stack([(v==FLOOR)&m[...,None] for v,m in zip(a,vis)])
    hi=np.stack([(v==CEILING)&m[...,None] for v,m in zip(a,vis)])
    interior=np.stack([(v>FLOOR)&(v<CEILING)&m[...,None] for v,m in zip(a,vis)])
    assert np.all(interior.sum(axis=0)[active]>=2)
    counts=[dict(gain=g,lower_censored_channels=int((lo[j]&active[...,None]).sum()),
                 upper_censored_channels=int((hi[j]&active[...,None]).sum()),
                 unsaturated_training_channels=int((interior[j]&active[...,None]).sum()),
                 excluded_channels=3*int((~vis[j]&active).sum())) for j,g in enumerate(GAINS)]
    return int((lo.any(axis=0)&active[...,None]).sum()),int((hi.any(axis=0)&active[...,None]).sum()),counts


def display(img):
    # Same fixed display-only highlight rolloff for both nominal and actual
    # pictures; native EXRs are never clipped or tone mapped.
    rgb=np.maximum(img[...,:3].astype(float),0.)
    rgb=rgb/(.75+rgb)
    rgb=np.where(rgb<.0031308,12.92*rgb,1.055*np.power(rgb,1/2.4)-.055)
    return Image.fromarray(np.round(255*rgb).astype(np.uint8),"RGB")


def panel(out,images,actual,truth,stats):
    im=Image.new("RGB",(1000,760),"#101923");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    d.text((16,10),"KIMO / Calibrated HDR bracket recovery",font=title,fill="#e9f4fa")
    d.text((16,44),"Controlled exposure brackets on actual CC0 stock: observed clipping, shorter valid exposure detail, native reconstruction.",font=body,fill="#a8c5d6")
    for i,frame in enumerate((0,1)):
        y=96+i*325
        orig=images["base"][frame]
        for j,(label,img) in enumerate([("Clipped nominal exposure",orig),("Native calibrated HDR radiance",actual[frame]),("Independent HDR scene control",truth[frame])]):
            x=15+j*329;d.text((x,y-21),label,font=body,fill="#e8f2f8")
            im.paste(display(img).resize((316,190),Image.Resampling.NEAREST),(x,y))
            crop=(42,23,114,63)
            im.paste(display(img).crop(crop).resize((180,100),Image.Resampling.NEAREST),(x+68,y+193))
    d.text((16,735),f"True upper-censored channels recovered: {stats['upper_censored_channels']:,} | exact protected pixels: {stats['protected_pixels']:,} | all displays use identical rolloff.",font=body,fill="#a9dfd2")
    im.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();images,truth=fixture(stock);inputs=write_inputs(out,images);req=request(inputs,out/"native")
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
        def altered(label,role,frames,first=FIRST):
            m,_,_=author(out/("altered-"+label),list(frames),first=first)
            arg=copy.deepcopy(req);arg["dest_dir"]=str(out/("refused-"+label))
            value={"directory":str(m.parent),"manifest_sha256":sha(m)}
            if role.startswith("training_"):
                _,i,k=role.split("_");arg["training"][int(i)][k]=value
            elif role.startswith("heldout_"):arg["heldout"][role.split("_")[1]]=value
            else:arg[role]=value
            return arg
        bad=copy.deepcopy(req);bad["training"][0]["capture"]["manifest_sha256"]="0"*64
        reject("bad_manifest","manifest SHA",bad)
        bad=copy.deepcopy(req);bad["training"][1]["capture"]=bad["training"][0]["capture"]
        reject("aliased_role","different actual canonical",bad)
        bad=copy.deepcopy(req);bad["heldout"]["gain"]=.124
        reject("unseparated_exposures","distinct and separated",bad)
        bad=copy.deepcopy(req);bad["black"][0]=.1
        reject("unresolved_encoded_threshold","exact representable FLOAT32",bad)
        bad=copy.deepcopy(req);bad["min_interior_margin"]=1e-6
        reject("ambiguous_review_gates","invalid review gates",bad)
        reject("wrong_region_frame_number","exact matching registered",altered("clock","repair_region",images["repair_region"],FIRST+1))
        reject("duplicate_capture_words","distinct exposure captures",altered("duplicate","training_1_capture",images["training_0_capture"]))
        # The outside protected image cannot launder measured words beyond
        # the declared original clip range.
        bad=images["training_0_capture"].copy();bad[0,0,0,0]=2.
        reject("capture_outside_declared_clip","outside declared encoded clipping",altered("range","training_0_capture",bad))
        # Mark the actual obstructed exposure visible; the real disagreed
        # source capture must now refuse instead of ghosting into output.
        vis=images["training_1_visibility"].copy();vis[:,:,:,0:3]=1.
        reject("unmasked_moving_occluder","training measured capture/radiance residual",altered("occluder","training_1_visibility",vis))
        # This active pixel lies outside the radiometrically enhanced patch,
        # but inside the selected repair; independent valid evidence exists.
        yy,xx=10,10
        bad=images["training_0_capture"].copy();bad[0,yy,xx,0]=np.float32(CEILING[0]-1e-6)
        reject("ambiguous_clipping_margin","ambiguous visible sample",altered("margin","training_0_capture",bad))
        bad=images["training_0_capture"].copy();bad[0,yy,xx,0]=np.float32(CEILING[0])
        reject("false_clip_endpoint","upper-censored response inconsistent",altered("false-clip","training_0_capture",bad))
        # Find true bright channel clipped in both longer exposures.
        active=images["repair_region"][0,...,0]==1.
        high=np.any(truth[0,...,:3]>2.05,axis=-1)&active
        by,bx=np.argwhere(high)[0]
        vis=images["training_2_visibility"].copy();vis[0,by,bx,:3]=0.
        reject("no_two_unsaturated_observations","at least two visible",altered("support","training_2_visibility",vis))
        vis=images["heldout_visibility"].copy();vis[-1,yy,xx,:3]=0.
        reject("late_heldout_not_visible","heldout exposure is not visible",altered("holdout-vis","heldout_visibility",vis))
        bad=images["heldout_capture"].copy();bad[-1,yy,xx,0]=CEILING[0]
        reject("late_heldout_saturated","heldout exposure must be unsaturated",altered("holdout-clip","heldout_capture",bad))
        bad=images["heldout_capture"].copy();bad[-1,yy,xx,0]+=.02
        reject("late_heldout_wrong_radiance","heldout measured capture/radiance residual",altered("holdout-resid","heldout_capture",bad))
        bad=copy.deepcopy(req);bad["max_rounding_radiance_bound"]=1e-8
        reject("insufficient_training_precision","training FLOAT32 exposure precision underresolved",bad)
        # Long enough training measurements still resolve the scene; an
        # independently weak short heldout does not meet the same bound.
        weak=capture(truth,1./256.)
        bad=altered("weak-heldout","heldout_capture",weak)
        bad["heldout"]["gain"]=1./256.;bad["max_rounding_radiance_bound"]=1e-6
        reject("insufficient_heldout_precision","heldout FLOAT32 exposure precision underresolved",bad)
        bad=images["base"].copy();bad[-1,7,10,0]+=.05
        reject("late_protected_collar_mismatch","protected collar radiance discrepancy",altered("collar","base",bad))
        bad=images["repair_region"].copy();bad[-1,yy,xx,:3]=.5
        reject("late_fractional_region","binary grayscale",altered("mask","repair_region",bad))
        bad=images["training_0_visibility"].copy();bad[-1,yy,xx,3]=.5
        reject("late_nonopaque_visibility","alpha must be exactly one",altered("alpha","training_0_visibility",bad))
        source=Path(inputs["base"]["directory"])/f"frame_{FIRST+N-1:08d}.exr";old=source.read_bytes();st=source.stat()
        decoy=images["base"][-1].copy();decoy[2,2,1]+=.125
        try:
            sdk_write(source,decoy,FIRST+N-1);assert source.stat().st_size==st.st_size
            os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns));reject("same_stat_source_substitution","reviewed SHA256",req)
        finally:
            source.write_bytes(old);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        before=c("get_project");result=c(TOOL,**req);assert result["published"] and before==c("get_project")
        actual=read_outputs(out/"native")
        assert result["receipt"]["manifest_sha256"]==sha(out/"native"/"manifest.json")
        reject("existing_destination","already exists",req)
        for i,(img,row) in enumerate(zip(actual,result["frame_metrics"])):
            active=images["repair_region"][i,...,0]==1.
            ref=truth[i].copy();ref[~active]=images["base"][i][~active]
            err=float(np.max(np.abs(img.astype(float)-ref)))
            assert err<2e-6 and np.array_equal(img[~active].view("u4"),ref[~active].view("u4"))
            lo,hi,counts=independent_counts(images,i)
            assert row["recovered_lower_censored_channels"]==lo and row["recovered_upper_censored_channels"]==hi
            assert row["visible_training_counts"]==counts
            assert row["active_reconstructed_pixels"]==int(active.sum()) and row["protected_exact_pixels"]==int((~active).sum())
            assert row["min_unsaturated_training_support"]>=2 and row["checked_collar_pixels"]>0
            assert row["max_collar_residual"]<2e-6 and row["max_holdout_radiance_residual"]<GATES["max_radiance_residual"]
            assert np.max(img[:,:,:3])>2. and np.min(img[active,:3])<-.3
            nominal=images["base"][i]
            improvement=np.abs(nominal[active,:3].astype(float)-ref[active,:3])
            assert improvement.max()>1.0 and hi>0 and lo>0
            rows.append(dict(frame=FIRST+i,words=int(ref.size),exact_words=int((img.view("u4")==ref.view("u4")).sum()),
                             max_rgba_error=err,nominal_max_lost_radiance=float(improvement.max()),**row))
        # Independent different heldout capture/gain is not a fitted input.
        another=.078125
        arg=altered("different-independent-heldout","heldout_capture",capture(truth,another))
        arg["heldout"]["gain"]=another;arg["dest_dir"]=str(out/"different-heldout")
        other=c(TOOL,**arg);assert other["published"]
        other_actual=read_outputs(out/"different-heldout")
        assert np.array_equal(actual.view("u4"),other_actual.view("u4")) and before==c("get_project")
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,
                                         "tone_map":False,"gamut_compress":False,"reference_white":100.})
        tr=c("add_track")["track_id"]
        ingest=c("ingest_verified_exr_sequence",directory=str(out/"native"),manifest_sha256=result["receipt"]["manifest_sha256"],track_id=tr,record_start_frame=0)
        assert len(ingest["frames"])==N and c("verify_original_media")["verified"]==N
    stats=dict(words=sum(r["words"] for r in rows),exact_words=sum(r["exact_words"] for r in rows),
               max_rgba_error=max(r["max_rgba_error"] for r in rows),upper_censored_channels=sum(r["recovered_upper_censored_channels"] for r in rows),
               lower_censored_channels=sum(r["recovered_lower_censored_channels"] for r in rows),protected_pixels=sum(r["protected_exact_pixels"] for r in rows),
               checked_collar_pixels=sum(r["checked_collar_pixels"] for r in rows),different_independent_heldout_exact_words=int(actual.size),
               verified_ingest_frames=N,negative_requests=len(refusals))
    panel(out,images,actual,truth,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,stats=stats,rows=rows,
               native_result=result,refusals=refusals,files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("native_result","files_sha256")},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

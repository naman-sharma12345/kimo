#!/usr/bin/env python3
"""Measured linear-polarization plate proof on controlled CC0 stock derivatives.

Six actual independently authored calibrated analyzer images encode a known
unpolarized stock plate and spatially varying fully linearly polarized veil.
Only four training captures fit the model. Two distinct heldouts and the
withheld clean image independently test it. A separate design-matrix SVD
oracle fits the actual decoded training words, not native pair arithmetic.
No photographed polarized sensor or generic glare-free recovery claim.
"""
import argparse
import copy
import hashlib
import json
import os
import sys
import threading
import time
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as stock_helper
from verified_mesh_warp_stock_proof import author,PROVENANCE,RATE,sha,sdk_read,sdk_write,preview

TOOL="separate_verified_polarization_plate_sequence"
W,H,N,FIRST=160,96,3,1601
ANGLES=np.array([0.,45.,90.,135.,22.5,67.5])
TARGET_ANGLE=31.25
GATES=dict(max_pair_abs_error=2e-6,max_heldout_abs_error=2e-6,max_residual_relative=1e-5,max_uncertainty_abs=2e-6,max_uncertainty_relative=1e-5)
DARK=np.array([[.03125+(i%2)*.015625,.0625+(i%3)*.03125,-.03125+(i%2)*.015625] for i in range(6)])
GAIN=np.array([[.5+i*.125,1.25+i*.125,1.75-i*.125] for i in range(6)])
SAT=np.array([[32.,48.,64.] for _ in range(6)])
DESIGN=.5*np.column_stack((np.ones(6),np.cos(np.deg2rad(2*ANGLES)),np.sin(np.deg2rad(2*ANGLES))))
# Independent stable pseudoinverse of the actual 4x3 training design.
US,S,VS=np.linalg.svd(DESIGN[:4],full_matrices=False)
PINV=(VS.T/S)@US.T


def rgba(rgb,alpha=1.):
    a=np.broadcast_to(alpha,rgb.shape[:-1])
    return np.dstack((rgb,a)).astype(np.float32)


def fixture(stock):
    stock_helper.W=W;stock_helper.H=H
    y,x=np.mgrid[:H,:W];x=x+.5;y=y+.5
    clean=[];veil=[];stokes=[];base=[];regions=[];caps=[[] for _ in ANGLES];vis=[[] for _ in ANGLES]
    for i in range(N):
        photo=stock_helper.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.9+i*.41).astype(float)
        # Known positive stock baseline in the calibrated physical region.
        photo=np.maximum(.012,photo*(1.25+.25*i))
        # Real stock derivative; controlled additive polarized reflected
        # veil with spatially varying orientation and RGB spectrum.
        band=np.exp(-((x-(48.+32*i)+.27*(y-H/2))/21.)**2)
        ridge=np.exp(-((y-(43.+5*i))/25.)**2)
        glare=(.22+2.15*band*ridge+0.5*np.exp(-((x-105.)/35.)**2))[...,None]*np.stack(
            [1.+0.12*np.cos(x*.06),0.86+0.07*np.sin(y*.11),0.66+0.18*np.cos(y*.07)],axis=-1)
        theta=.2+.8*x/W-.46*y/H+.31*i
        core=(x>=23)&(x<137)&(y>=16)&(y<80)
        weight=np.clip(np.minimum.reduce([x-10,W-10-x,y-6,H-6-y])/8.,0.,1.)
        # Actual exact dark measurements; no measurable orientation here.
        black=(x>=74)&(x<79)&(y>=42)&(y<47)
        photo[black]=0.;glare[black]=0.
        I=photo+glare;Q=glare*np.cos(2*theta[...,None]);U=glare*np.sin(2*theta[...,None])
        sk=np.stack((I,Q,U),axis=-1)
        alpha=np.ones((H,W))
        # Protected exterior is deliberately signed/HDR, hidden straight
        # RGB at zero alpha and partial alpha: no global renormalization.
        b=I.copy();outside=weight==0.
        hidden=outside&(x<8)&(y<12);alpha[hidden]=0.;b[hidden]=[110.,-91.,72.]
        signed=outside&(x>W-8)&(y>H-8);alpha[signed]=.375;b[signed]=[-.42,3.5,-0.125]
        b[0,0]=[-0.,-85.,55.];alpha[0,0]=0.
        base.append(rgba(b,alpha));regions.append(rgba(np.repeat(weight[...,None],3,axis=-1)))
        clean.append(photo);veil.append(glare);stokes.append(sk)
        for a in range(6):
            # Authored *independent* actual capture responses. Heldouts
            # are generated directly from known control, never predicted
            # from training observations or decoded model.
            intensity=np.einsum("hwcs,s->hwc",sk,DESIGN[a])
            raw=DARK[a]+GAIN[a]*intensity
            opaque=np.ones((H,W))
            valid=np.ones((H,W))
            # Independently excluded pixels wholly outside active region.
            invalid=outside&(((x.astype(int)+3*y.astype(int)+a+i)%7)==0)
            valid[invalid]=0.;opaque[invalid]=0.;raw[invalid]=[33.,-41.,19.]
            caps[a].append(rgba(raw,opaque));vis[a].append(rgba(np.repeat(valid[...,None],3,axis=-1)))
        assert np.all(weight[core]==1.)
    return dict(clean=np.stack(clean),veil=np.stack(veil),stokes=np.stack(stokes),base=np.stack(base),region=np.stack(regions),
                captures=np.array(caps),visibility=np.array(vis))


def source(manifest):
    return dict(directory=str(manifest.parent),manifest_sha256=sha(manifest))


def standard_req(out,manifests):
    entries=[]
    for i,angle in enumerate(ANGLES):
        entries.append(dict(angle_degrees=float(angle),dark_rgb=DARK[i].tolist(),throughput_rgb=GAIN[i].tolist(),saturation_rgb=SAT[i].tolist(),
                            capture=source(manifests[f"capture{i}"]),visibility=source(manifests[f"visibility{i}"])))
    return dict(training=entries[:4],heldout=entries[4:],base=source(manifests["base"]),repair_region=source(manifests["region"]),
                target={"mode":"remove_measured_linear_component","strength":1.},dest_dir=str(out/"removed"),**GATES)


def sdk_outputs(directory):
    m=json.loads((directory/"manifest.json").read_text());images=[]
    assert m["alpha"]=="straight" and m["storage"]=="float32" and m["rate"]=={"num":RATE[0],"den":RATE[1]} and m["gamut"]==0 and m["reference_white_nits"]==100.
    assert [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+N))
    for r in m["frames"]:
        path=directory/r["file"];assert path.stat().st_size==r["bytes"] and sha(path)==r["sha256"]
        a,h=sdk_read(path)
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==r["frame"] and h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1]
        images.append(a)
    return m,np.stack(images)


def oracle(data,target):
    # Entire picture, actual decoded F32 training words. Masked capture
    # values are not used as observations; evaluate vectorized math, then
    # select exactly the active covered region for reconstructed output.
    raw=data["captures"][...,:3].astype(float)
    m=(raw-DARK[:,None,None,None,:])/GAIN[:,None,None,None,:]
    z=np.einsum("sa,anhwc->nhwcs",PINV,m[:4])
    I,Q,U=np.moveaxis(z,-1,0);P=np.hypot(Q,U)
    if target["mode"]=="remove_measured_linear_component":
        pred=I-target["strength"]*P
        known=data["stokes"][...,0]-target["strength"]*data["veil"]
    else:
        theta=np.deg2rad(2*target["angle_degrees"]);v=np.array([.5,.5*np.cos(theta),.5*np.sin(theta)])
        pred=np.einsum("nhwcs,s->nhwc",z,v);known=np.einsum("nhwcs,s->nhwc",data["stokes"],v)
    w=data["region"][...,0];active=w>0.;full=w==1.
    result=data["base"].copy();expected=result.copy()
    for o,v in [(result,pred),(expected,known)]:
        blend=data["base"][...,:3].astype(float)*(1-w[...,None])+v*w[...,None]
        o[...,:3][active]=blend[active].astype(np.float32)
    # Separate heldout residual and opposing pair consistency computed on
    # actual decoded captures; no oracle uses heldouts to fit.
    ho=np.einsum("as,nhwcs->anhwc",DESIGN[4:],z)
    return result,expected,z,m,ho,active,full


def rendered_panel(out,data,actual,stats):
    canvas=Image.new("RGB",(1120,760),"#111b26");draw=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    draw.text((16,8),"KIMO / Measured linear polarization plate separation",font=title,fill="#eef5fa")
    draw.text((16,44),"Controlled CC0 stock + authored polarized veil. Actual native FLOAT32 removal and virtual analyzer, not generic glare recovery.",font=body,fill="#b4cbd9")
    for i in range(2):
        y=100+310*i
        for n,(label,im) in enumerate([("Glare-bearing plate",data["base"][i]),("Native measured component removal",actual["removed"][i]),("Native virtual analyzer (31.25°)",actual["analyzer"][i])]):
            x=16+n*368;draw.text((x,y-22),label,font=body,fill="#e6eff8")
            canvas.paste(preview(im).resize((352,211),Image.Resampling.NEAREST),(x,y))
        # Known withheld underlying clean stock, independently authored.
        ideal=rgba(data["clean"][i])
        draw.text((18,y+224),f"Frame {FIRST+i} | Clean underlying stock reference (controlled oracle, not engine input).",font=body,fill="#9dcac5")
        canvas.paste(preview(ideal).resize((115,69),Image.Resampling.BILINEAR),(984,y+222))
    draw.text((16,735),f"Core clean-reference RMS {stats['before_clean_rms']:.5f} -> {stats['after_clean_rms']:.3g}; native SVD oracle max error {stats['max_svd_error']:.3g}.",font=body,fill="#c3e6d8")
    canvas.save(out/"comparison.png")


def words_sha(x):
    return hashlib.sha256(np.asarray(x,"<f4").tobytes()).hexdigest()


def run(binary,stock,out):
    out.mkdir();data=fixture(stock)
    manifests={}
    for role,im in [("base",data["base"]),("region",data["region"]),*[(f"capture{i}",data["captures"][i]) for i in range(6)],
                    *[(f"visibility{i}",data["visibility"][i]) for i in range(6)]]:
        p,x,_=author(out/role,list(im),first=FIRST)
        manifests[role]=p;assert np.array_equal(np.stack(x).view("u4"),im.view("u4"))
    req=standard_req(out,manifests)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    actual={};rows=[];receipts={};negative={}
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,request):
            baseline=c("get_project");dest=Path(request["dest_dir"]);listing={p.name for p in out.iterdir()}
            old={p.name:sha(p) for p in dest.iterdir()} if dest.exists() else None
            try:c(TOOL,**request)
            except KimoError as e:
                assert needle in str(e),(label,str(e));negative[label]=str(e)
            else:raise AssertionError("unexpected success "+label)
            assert c("get_project")==baseline and {p.name for p in out.iterdir()}==listing
            if old is not None:assert {p.name:sha(p) for p in dest.iterdir()}==old
        def replace_image(label,i,modify,visibility=False):
            arr=data["visibility" if visibility else "captures"][i].copy()
            modify(arr[-1])
            p,_,_=author(out/(label+"-input"),list(arr),first=FIRST)
            a=copy.deepcopy(req);role=a["training" if i<4 else "heldout"][i if i<4 else i-4]
            role["visibility" if visibility else "capture"]=source(p);a["dest_dir"]=str(out/("refused-"+label))
            return a
        bad=copy.deepcopy(req);bad["heldout"][0]["capture"]["manifest_sha256"]="0"*64
        reject("manifest_hash","manifest SHA256 mismatch",bad)
        bad=copy.deepcopy(req);bad["heldout"][0]["angle_degrees"]=45.
        reject("nonindependent_angle","exact ordered analyzer angles",bad)
        bad=copy.deepcopy(req);bad["heldout"][0]["capture"]=bad["training"][0]["capture"]
        reject("alias_capture_role","distinct actual canonical package directory",bad)
        du,_,_=author(out/"duplicate-raw",list(data["captures"][0]),first=FIRST)
        # A separate package containing a copied training recording is not
        # automatically a content-identity error; with known calibration
        # its actual response must independently support the heldout angle.
        bad=copy.deepcopy(req);bad["heldout"][0]["capture"]=source(du)
        for key in ("dark_rgb","throughput_rgb","saturation_rgb"):
            bad["heldout"][0][key]=bad["training"][0][key]
        reject("inconsistent_copied_training_as_holdout","heldout analyzer 22.5",bad)
        reject("wrong_training_count","exactly four",dict(req,training=req["training"][:3]))
        reject("wrong_heldout_count","exactly four",dict(req,heldout=req["heldout"][:1]))
        bad=copy.deepcopy(req);bad["training"][0]["throughput_rgb"][0]=0.
        reject("invalid_throughput","positive throughput",bad)
        bad=copy.deepcopy(req);bad["training"][0]["saturation_rgb"][0]=bad["training"][0]["dark_rgb"][0]
        reject("invalid_saturation_calibration","distinct saturation",bad)
        reject("invalid_virtual_angle","analyzer angle",dict(req,target={"mode":"virtual_linear_analyzer","angle_degrees":180.}))
        reject("invalid_removal_strength","removal strength",dict(req,target={"mode":"remove_measured_linear_component","strength":1.5}))
        reject("underresolved_precision","precision gate",dict(req,max_uncertainty_abs=1e-9,max_uncertainty_relative=0.))
        # All perturbations are in the late frame at a physically active
        # visible pixel, so any staged earlier frames must be removed.
        y,x=35,60
        def edit(delta):
            return lambda a:a.__setitem__((y,x,0),a[y,x,0]+delta)
        reject("opposing_pair_mismatch","opposing calibrated analyzer pair",replace_image("pair",0,edit(.03)))
        for i,ang in [(4,"22.5"),(5,"67.5")]:
            reject(f"heldout_{i}_mismatch",f"heldout analyzer {ang}",replace_image(f"heldout-{i}",i,edit(.035)))
        reject("recorded_clipped","saturation",replace_image("clipped",3,lambda a:a.__setitem__((y,x,0),SAT[3,0])))
        reject("below_calibrated_black","below reviewed black",replace_image("below-black",1,lambda a:a.__setitem__((y,x,0),DARK[1,0]-.01)))
        reject("heldout_visibility_missing","lacks independently visible",replace_image("missing-visibility",5,lambda a:a.__setitem__((y,x,slice(0,3)),0.),True))
        reject("nonbinary_visibility","canonical binary",replace_image("fractional-visibility",4,lambda a:a.__setitem__((0,0,slice(0,3)),.5),True))
        reject("partial_capture_alpha","opaque active evidence",replace_image("partial-alpha",2,lambda a:a.__setitem__((y,x,3),.5)))
        for label,z,needle in [("nonphysical_cone",[2.,1.5,1.5],"physical I"),("unresolved_physical_boundary",[2.,2.,0.],"physical linear Stokes margin")]:
            bad=copy.deepcopy(req)
            for i in range(4):
                arr=data["captures"][i].copy()
                arr[-1,y,x,0]=DARK[i,0]+GAIN[i,0]*(DESIGN[i]@z)
                path,_,_=author(out/f"{label}-{i}",list(arr),first=FIRST)
                bad["training"][i]["capture"]=source(path)
            reject(label,needle,bad)
        bad_base=data["base"].copy();bad_base[-1,y,x,3]=.5
        pp,_,_=author(out/"invalid-active-base",list(bad_base),first=FIRST)
        reject("partial_active_base","active base",dict(req,base=source(pp)))
        # Foreign exact rate asserted by manifest (before any source read).
        pp=out/"clock-mismatch";pp.mkdir()
        for row in manifests["capture0"].parent.glob("*.exr"):
            (pp/row.name).write_bytes(row.read_bytes())
        doc=json.loads(manifests["capture0"].read_text());doc["rate"]={"num":24,"den":1}
        mp=pp/"manifest.json";mp.write_text(json.dumps(doc)+"\n")
        bad=copy.deepcopy(req);bad["training"][0]["capture"]=source(mp)
        reject("wrong_registered_clock","exact same registered raster",bad)
        # Content-pin decoy with exact original size and restored mtime.
        original=manifests["capture0"].parent/f"frame_{FIRST:08}.exr"
        stamp=original.stat();old=original.read_bytes()
        decoy=data["captures"][0][0].copy();decoy[y,x,0]+=.125
        decoy_path=out/"same-stat-decoy.exr";sdk_write(decoy_path,decoy,FIRST);new=decoy_path.read_bytes()
        assert len(new)==len(old)
        try:
            original.write_bytes(new);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
            reject("same_stat_source_pin","reviewed SHA256",req)
        finally:
            original.write_bytes(old);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        # Genuine late race against an already consumed source. Wait for
        # first staged native output frame (all first-frame inputs have
        # been checked and loaded), replace its source, preserve size/mtime.
        race_done=threading.Event();stop=threading.Event();race_errors=[]
        def race():
            try:
                end=time.monotonic()+90.
                while not stop.is_set() and time.monotonic()<end:
                    if any((p/f"frame_{FIRST:08}.exr").exists() for p in out.glob(".kimo-verified-sequence-*")):
                        original.write_bytes(new);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                        race_done.set();return
                    time.sleep(.005)
            except BaseException as e:race_errors.append(str(e))
        t=threading.Thread(target=race);t.start()
        try:
            reject("late_post_snapshot_source_race","reviewed SHA256",dict(req,dest_dir=str(out/"race-refused")))
            assert race_done.is_set() and not race_errors,(race_done.is_set(),race_errors)
        finally:
            stop.set();t.join();original.write_bytes(old);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        baseline=c("get_project")
        for name,target in [("removed",req["target"]),("analyzer",{"mode":"virtual_linear_analyzer","angle_degrees":TARGET_ANGLE}),
                            ("heldout-analyzer",{"mode":"virtual_linear_analyzer","angle_degrees":22.5})]:
            request=dict(req,dest_dir=str(out/name),target=target)
            rr=c(TOOL,**request);assert rr["published"] and c("get_project")==baseline
            _,im=sdk_outputs(out/name);actual[name]=im;receipts[name]=rr
            assert rr["receipt"]["manifest_sha256"]==sha(out/name/"manifest.json")
            ref,known,z,measurements,ho,active,full=oracle(data,target)
            assert np.array_equal(im[~active].view("u4"),data["base"][~active].view("u4"))
            assert np.array_equal(im[...,3].view("u4"),data["base"][...,3].view("u4"))
            for f in range(N):
                row=rr["frame_metrics"][f]
                err=float(np.abs(im[f].astype(float)-ref[f]).max())
                true_err=float(np.abs(im[f].astype(float)-known[f]).max())
                assert err<2e-6 and true_err<3e-6,(name,f,err,true_err)
                assert row["active_pixels"]==int(active[f].sum()) and row["protected_exact_pixels"]==int((~active[f]).sum())
                assert row["output_rgba_f32le_sha256"]==words_sha(im[f])
                assert row["measured_rgb_channels"]==3*int(active[f].sum())
                expect_dark=int(np.count_nonzero(np.all(measurements[:,f]==0.,axis=0)[active[f]]))
                assert row["exact_all_recorded_dark_channels"]==expect_dark
                # Independent measured SVD Stokes and true authored
                # control both obey the physical cone; no silent clamping.
                s=z[f,active[f]];I,Q,U=np.moveaxis(s,-1,0);P=np.hypot(Q,U)
                assert np.all(I>=0.) and np.all(P<=I)
                assert abs(row["max_measured_intensity"]-float(I.max()))<1e-10
                assert abs(row["max_measured_linear_polarization"]-float(P.max()))<1e-10
                nonblack=I>0.
                assert abs(row["max_degree_of_linear_polarization"]-float((P[nonblack]/I[nonblack]).max()))<1e-10
                true_model=data["stokes"][f,active[f]]
                dI,dQ,dU=np.moveaxis(s-true_model,-1,0)
                independent_model_error=float(np.max(np.abs(dI)+np.hypot(dQ,dU)))
                assert independent_model_error<=row["max_model_uncertainty"]+1e-12
                margin=float((I[nonblack]-P[nonblack]).min())
                assert 0.<=row["min_certified_physical_margin"]<=margin+1e-12
                for i in range(6):
                    tag=f"training_{i}" if i<4 else f"heldout_{i-4}"
                    assert row["input_rgba_f32le_sha256"][tag+"_capture"]==words_sha(data["captures"][i,f])
                    assert row["input_rgba_f32le_sha256"][tag+"_visibility"]==words_sha(data["visibility"][i,f])
                ref_pair=np.abs(measurements[0,f]+measurements[2,f]-measurements[1,f]-measurements[3,f])[active[f]].max()
                assert abs(row["max_opposing_pair_residual"]-ref_pair)<1e-10
                for i in range(2):
                    r=float(np.abs(ho[i,f]-measurements[i+4,f])[active[f]].max())
                    assert abs(row["max_heldout_residual"][i]-r)<1e-10
                rows.append(dict(operation=name,frame=FIRST+f,words=int(im[f].size),svd_exact_words=int((im[f].view("u4")==ref[f].view("u4")).sum()),
                                 max_svd_error=err,max_known_control_error=true_err,independent_known_stokes_error=independent_model_error,
                                 independent_svd_min_physical_margin=margin,
                                 protected_exact_pixels=int((~active[f]).sum()),native=row))
            if name=="heldout-analyzer":
                # A virtual calibrated analyzer at the independently
                # measured 22.5-degree angle must predict heldout words,
                # apart from the expected native target float rounding.
                assert np.max(np.abs(im[...,:3].astype(float)-measurements[4])[full])<3e-6
        # Physically valid null polarization: independently authored
        # source packages at each angle, identical calibrated analyzer
        # words and exact I/2 response. No artificial pairwise difference
        # or raw word uniqueness criterion may reject this measurement.
        neutral_req=copy.deepcopy(req);neutral_req["dest_dir"]=str(out/"neutral-unpolarized")
        active=data["region"][...,0]>0.
        signal=np.where(active[...,None],data["base"][...,:3],0.).astype(float)
        raw=signal*.5*GAIN[0]+DARK[0]
        neutral_images=np.stack([rgba(v) for v in raw])
        for i,role in enumerate(neutral_req["training"]+neutral_req["heldout"]):
            p,words,_=author(out/f"neutral-capture-{i}",list(neutral_images),first=FIRST)
            assert np.array_equal(np.stack(words).view("u4"),neutral_images.view("u4"))
            role["capture"]=source(p);role["dark_rgb"]=DARK[0].tolist()
            role["throughput_rgb"]=GAIN[0].tolist();role["saturation_rgb"]=SAT[0].tolist()
        nr=c(TOOL,**neutral_req);assert nr["published"] and c("get_project")==baseline
        _,neutral=sdk_outputs(out/"neutral-unpolarized");receipts["neutral-unpolarized"]=nr
        decoded_I=2.*(neutral_images[...,:3].astype(float)-DARK[0])/GAIN[0]
        w=data["region"][...,0,None]
        neutral_expected=data["base"].copy()
        neutral_expected[...,:3][active]=(data["base"][...,:3].astype(float)*(1.-w)+decoded_I*w)[active].astype(np.float32)
        neutral_error=float(np.abs(neutral.astype(float)-neutral_expected).max())
        neutral_base_error=float(np.abs(neutral.astype(float)-data["base"]).max())
        assert neutral_error<1e-6 and neutral_base_error<1e-6
        assert np.array_equal(neutral[~active].view("u4"),data["base"][~active].view("u4"))
        assert np.array_equal(neutral[...,3].view("u4"),data["base"][...,3].view("u4"))
        for row in nr["frame_metrics"]:
            assert row["max_measured_linear_polarization"]==0. and row["max_degree_of_linear_polarization"]==0.
            hashes=row["input_rgba_f32le_sha256"]
            assert len({hashes[f"training_{i}_capture"] for i in range(4)}|{hashes[f"heldout_{i}_capture"] for i in range(2)})==1
        reject("existing_destination","already exists",req)
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ing=c("ingest_verified_exr_sequence",directory=str(out/"removed"),manifest_sha256=receipts["removed"]["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==N and c("verify_original_media")["verified"]==N
        # The new transparent-straight producer must use the SAME
        # manifest/import contract, preserving complete hidden signed
        # straight words as pinned source data before compositing.
        for i,row in enumerate(ing["frames"]):
            assert row["decoded_straight_rgba_f32le_sha256"]==words_sha(actual["removed"][i])
        def replay(name):
            dest=out/name
            r=c("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=0,frame_count=N,alpha_mode="associated")
            assert r["manifest_sha256"]==sha(dest/"manifest.json") and r["transparent_canvas"]
            m=json.loads((dest/"manifest.json").read_text());arr=[]
            for row in m["frames"]:
                pp=dest/row["file"];assert sha(pp)==row["sha256"]
                img,_=sdk_read(pp);arr.append(img)
            return np.stack(arr)
        first_replay=replay("timeline-replay");warm_replay=replay("timeline-warm-replay")
        expected=actual["removed"].copy();expected[...,:3]*=expected[...,3,None]
        expected[...,:3][expected[...,3]==0.]=0.
        replay_error=float(np.abs(first_replay.astype(float)-expected).max())
        assert replay_error<2e-6
        assert np.array_equal(first_replay.view("u4"),warm_replay.view("u4"))
        # Warm associated compositing/export must not let a same-stat
        # source replacement reuse an apparently valid cached image.
        pinned=out/"removed"/f"frame_{FIRST:08}.exr";old=pinned.read_bytes();st=pinned.stat()
        changed=bytearray(old);changed[-1]^=1
        before_project=c("get_project");before_listing={p.name for p in out.iterdir()}
        try:
            pinned.write_bytes(changed);os.utime(pinned,ns=(st.st_atime_ns,st.st_mtime_ns))
            try:c("export_scene_linear_exr_sequence",dest_dir=str(out/"refused-warm-pinned-source"),start_frame=0,frame_count=N,alpha_mode="associated")
            except KimoError as e:
                assert "pinned original" in str(e) and ("identity mismatch" in str(e) or "SHA-256" in str(e)),str(e)
                negative["warm_pinned_source_same_stat_decoy"]=str(e)
            else:raise AssertionError("unexpected warm-cache use of replaced pinned original")
            assert c("get_project")==before_project and {p.name for p in out.iterdir()}==before_listing
        finally:
            pinned.write_bytes(old);os.utime(pinned,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert c("verify_original_media")["verified"]==N
    full=data["region"][...,0]==1.
    before=float(np.sqrt(np.mean((data["base"][...,:3].astype(float)-data["clean"])[full]**2)))
    after=float(np.sqrt(np.mean((actual["removed"][...,:3].astype(float)-data["clean"])[full]**2)))
    assert before>.25 and after<1e-6
    stats=dict(native_words=sum(r["words"] for r in rows),svd_exact_words=sum(r["svd_exact_words"] for r in rows),
               max_svd_error=max(r["max_svd_error"] for r in rows),max_known_control_error=max(r["max_known_control_error"] for r in rows),
               protected_exact_pixels=sum(r["protected_exact_pixels"] for r in rows),before_clean_rms=before,after_clean_rms=after,
               max_independent_heldout_residual=max(max(r["native"]["max_heldout_residual"]) for r in rows),
               max_model_uncertainty=max(r["native"]["max_model_uncertainty"] for r in rows),max_output_uncertainty=max(r["native"]["max_output_uncertainty"] for r in rows),
               exact_black_channels_per_removal=sum(r["native"]["exact_all_recorded_dark_channels"] for r in rows if r["operation"]=="removed"),
               design_condition=float(S.max()/S.min()),negative_requests=len(negative),verified_ingest_frames=N,
               null_polarization_words=int(neutral.size),null_polarization_exact_oracle_words=int((neutral.view("u4")==neutral_expected.view("u4")).sum()),
               null_polarization_max_oracle_error=neutral_error,null_polarization_max_base_error=neutral_base_error,
               null_polarization_same_word_distinct_sources=6,timeline_replay_max_associated_error=replay_error,
               warm_replay_exact_words=int(warm_replay.size))
    rendered_panel(out,data,actual,stats)
    p=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,stats=stats,rows=rows,
           calibration={"angles":ANGLES.tolist(),"dark":DARK.tolist(),"throughput":GAIN.tolist(),"saturation":SAT.tolist(),"gates":GATES,"virtual_angle":TARGET_ANGLE},
           native_receipts=receipts,negative=negative,files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(p,indent=2)+"\n");print(json.dumps(stats,indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

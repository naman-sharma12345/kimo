#!/usr/bin/env python3
"""Measured field/RGB lens increment on controlled real CC0 stock.

Actual separately authored dark, twelve primary captures, two off-grid
mixed colors and simultaneous pair record a known spatially varying
linear optical increment. Independent NumPy tensor contraction of
actual decoded calibration words verifies full native output and
heldout responses. Controlled response/primary isolation, not
photographed real lens calibration or guessed flare recovery.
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
from verified_mesh_warp_stock_proof import PROVENANCE,sha,sdk_read,preview
from tracked_plate_insert_sequence_stock_proof import CHROMA

TOOL="match_verified_lens_emitter_response_sequence"
W,H,N,FIRST=160,96,4,1901
RATE=(24000,1001);CAL_RATE=(24,1);CAL_FRAME=901
FIELD_MIN=np.array([20.,12.]);FIELD_MAX=np.array([140.,84.])
CORNERS=np.array([FIELD_MIN,[FIELD_MAX[0],FIELD_MIN[1]],[FIELD_MIN[0],FIELD_MAX[1]],FIELD_MAX])
STRENGTH=np.array([[.75,.875,.9375],[.9375,.75,.8125],[.8125,.9375,.75],[.875,.875,.8125]])
SAT=np.array([8.,10.,12.])
A=dict(position=[53.5,34.],energy_rgb=[.45,.25,.12])
B=dict(position=[104.,60.],energy_rgb=[.15,.42,.35])
TARGETS=[
    [dict(position=[45.,36.],energy_rgb=[.42,.18,.08])],
    [dict(position=[65.,45.],energy_rgb=[.28,.22,.10]),dict(position=[113.,59.],energy_rgb=[.18,.30,.25])],
    [dict(position=[108.,37.],energy_rgb=[.12,.25,.40])],
    [],
]
GATES=dict(max_heldout_abs_error=2e-6,max_pair_superposition_abs_error=2e-6,max_residual_relative=1e-5,max_uncertainty_abs=3e-6,max_uncertainty_relative=1e-5)


def rgba(rgb,a=1.):
    return np.dstack((rgb,np.broadcast_to(a,rgb.shape[:-1]))).astype(np.float32)


def weights(emitters):
    # Independent field/color tensor: coefficients do NOT incorporate
    # measured primary strength. The oracle normalizes raw captures
    # explicitly, then contracts the resulting full response tensor.
    q=np.zeros((4,3))
    for e in emitters:
        u,v=(np.asarray(e["position"])-FIELD_MIN)/(FIELD_MAX-FIELD_MIN)
        t=np.array([(1-u)*(1-v),u*(1-v),(1-u)*v,u*v])
        q+=t[:,None]*np.array(e["energy_rgb"])[None,:]
    return q


def predict(k,emitters):
    return np.einsum("kc,kchwo->hwo",weights(emitters),k,optimize=False)


def fixture(stock):
    stock_helper.W=W;stock_helper.H=H
    yy,xx=np.mgrid[:H,:W];x=xx+.5;y=yy+.5
    # Known residual-only optical atlas: broad veil, chromatic ghosts
    # and horizontal anamorphic streaks, with explicit field-dependent
    # full RGB transfer. No native procedural lens flare is employed.
    K=np.zeros((4,3,H,W,3))
    color_transfer=np.array([[1.,.15,.09],[.19,.85,.13],[.11,.22,1.05]])
    for k,(sx,sy) in enumerate(CORNERS):
        gx=W/2-.62*(sx-W/2);gy=H/2-.58*(sy-H/2)
        veil=.19*np.exp(-.5*(((x-gx)/34.)**2+((y-gy)/22.)**2))
        streak=.36*np.exp(-.5*((y-sy)/2.1)**2)*np.exp(-.5*((x-W/2)/49.)**2)
        gx2=W/2+.28*(sx-W/2);gy2=H/2+.22*(sy-H/2)
        d=np.sqrt(((x-gx2)/14.)**2+((y-gy2)/11.)**2)
        ring=.52*np.exp(-.5*((d-1.)/.24)**2)
        g3x=W/2-.23*(sx-W/2);g3y=H/2-.18*(sy-H/2)
        disk=.25*np.exp(-.5*(((x-g3x)/5.5)**2+((y-g3y)/6.5)**2))
        for c in range(3):
            for o in range(3):
                K[k,c,:,:,o]=color_transfer[c,o]*(veil+streak)+(.06+.42*color_transfer[c,o])*ring
                K[k,c,:,:,o]+=(.08+.3*color_transfer[c,(o+1)%3])*disk
        # Deliberate high-response ghost witness. Individual primary and
        # actual off-grid pair exposures remain unsaturated, but putting
        # the entire admitted pair at this corner must refuse saturation.
        if k==0:
            spot=np.exp(-.5*(((x-19.5)/1.1)**2+((y-16.5)/1.1)**2))
            K[k,:,:, :,0]+=5.6*spot[None,:,:]
        K[k,:,:, :, :][:,:8,:8,:]=0. # exact measured no increment region
    dark=np.stack([.03125+.003*np.sin(x*.08)*np.cos(y*.07),
                   -.015625+.0015*np.cos(y*.09),
                   .0625+.004*np.sin(y*.06)],axis=-1).astype(np.float32)
    primary=np.empty((4,3,H,W,4),np.float32)
    for k in range(4):
        for c in range(3):primary[k,c]=rgba(dark.astype(float)+STRENGTH[k,c]*K[k,c])
    holds=np.stack([rgba(dark.astype(float)+predict(K,[A])),rgba(dark.astype(float)+predict(K,[B])),
                    rgba(dark.astype(float)+predict(K,[A,B]))])
    base=[];region=[]
    for i,emitters in enumerate(TARGETS):
        stock_rgb=stock_helper.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.91+.33*i).astype(float)*1.12
        # The base may contain the explicitly rendered direct emitter
        # core. Calibration is controlled reviewed flare-only residual,
        # whose optical increment is absent from this base.
        for e in emitters:
            sx,sy=e["position"];core=np.exp(-.5*(((x-sx)/1.15)**2+((y-sy)/1.15)**2))
            stock_rgb+=core[...,None]*np.asarray(e["energy_rgb"])*10.
        stock_rgb[36:39,78:83,1]=-.25
        weight=np.clip(np.minimum.reduce([x-6,W-6-x,y-6,H-6-y])/6.,0.,1.)
        alpha=np.ones((H,W))
        hidden=(weight==0)&(x<6)&(y<6);stock_rgb[hidden]=[-0.,-97.,72.];alpha[hidden]=0.
        part=(weight==0)&(x>W-5)&(y>H-5);stock_rgb[part]=[-.4,7.,-.3];alpha[part]=.37
        if not emitters:
            alpha[40:48,90:111]=0.4;alpha[31:36,22:32]=0.;stock_rgb[31:36,22:32]=[-0.,-60.,88.]
        base.append(rgba(stock_rgb,alpha));region.append(rgba(np.repeat(weight[...,None],3,axis=-1)))
    return dict(known=K,dark=rgba(dark),primary=primary,holdout=holds,base=np.stack(base),region=np.stack(region))


def oracle(data):
    dark=data["dark"][...,:3].astype(float)
    measured=(data["primary"][...,:3].astype(float)-dark[None,None])/STRENGTH[:,:,None,None,None]
    assert measured.min()>=0.
    h=data["holdout"][...,:3].astype(float)-dark
    estimates=np.stack([predict(measured,[A]),predict(measured,[B]),predict(measured,[A,B])])
    residual=np.max(np.abs(estimates-h),axis=(1,2,3))
    pair=float(np.max(np.abs(h[2]-h[0]-h[1])))
    rows=[];output=[];truth=[];naive=[]
    for i,l in enumerate(TARGETS):
        ref=predict(measured,l);known=predict(data["known"],l)
        base=data["base"][i];r=data["region"][i,...,0]
        # Deliberately incorrect spatially fixed average field response
        # control, not a claimed comparison with any external software.
        center=np.mean(measured,axis=0)
        wrong=np.einsum("c,chwo->hwo",np.sum(np.array([e["energy_rgb"] for e in l]),axis=0) if l else np.zeros(3),center)
        images=[]
        for inc in (ref,known,wrong):
            a=base.copy();positive=(r[...,None]>0.)&(inc>0.)
            q=base[...,:3].astype(float)+r[...,None]*inc
            a[...,:3][positive]=q[positive].astype(np.float32);images.append(a)
        output.append(images[0]);truth.append(images[1]);naive.append(images[2])
        rows.append(dict(active=int((r>0.).sum()),protected=int((r==0.).sum()),
                         max_measured_increment=float(ref.max()),max_naive_fixed_field_error=float(np.abs(images[2].astype(float)-images[1]).max())))
    return np.stack(output),np.stack(truth),np.stack(naive),measured,residual,pair,rows


def sdk_write_clock(path,texture,frame,rate):
    attrs={"type":OpenEXR.scanlineimage,"compression":OpenEXR.NO_COMPRESSION,"chromaticities":CHROMA,
           "whiteLuminance":100.,"colorInteropID":"lin_rec709_scene","kimoAlphaMode":"straight",
           "kimoPlateFrame":int(frame),"kimoPlateRateNum":rate[0],"kimoPlateRateDen":rate[1]}
    with OpenEXR.File(attrs,{k:np.ascontiguousarray(texture[...,i]) for i,k in enumerate("RGBA")}) as f:f.write(str(path))


def author_clock(folder,images,first,rate):
    folder.mkdir();rows=[];decoded=[]
    for i,img in enumerate(images):
        frame=first+i;path=folder/f"frame_{frame:08d}.exr";sdk_write_clock(path,img,frame,rate)
        a,h=sdk_read(path);assert np.array_equal(a.view("u4"),img.view("u4"))
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==frame and (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==rate
        rows.append(dict(frame=frame,file=path.name,bytes=path.stat().st_size,sha256=sha(path)));decoded.append(a)
    m=dict(schema="kimo.verified-exr-sequence.1",width=W,height=H,first_frame=first,rate={"num":rate[0],"den":rate[1]},
           transfer="scene_linear",gamut=0,reference_white_nits=100.,alpha="straight",storage="float32",frames=rows)
    p=folder/"manifest.json";p.write_text(json.dumps(m,indent=2)+"\n")
    return p,np.stack(decoded)


def source(p):
    return dict(directory=str(p.parent),manifest_sha256=sha(p))


def req(out,m):
    return dict(dark=source(m["dark"]),field_min_xy=FIELD_MIN.tolist(),field_max_xy=FIELD_MAX.tolist(),
                corners=[dict(position=CORNERS[k].tolist(),primary_strength_rgb=STRENGTH[k].tolist(),
                              primary_captures=[source(m[f"corner{k}-primary{c}"]) for c in range(3)]) for k in range(4)],
                heldout=[dict(emitter=A,capture=source(m["heldout-a"])),dict(emitter=B,capture=source(m["heldout-b"]))],
                simultaneous_pair_capture=source(m["pair"]),saturation_rgb=SAT.tolist(),base=source(m["base"]),repair_region=source(m["region"]),
                response_scope="reviewed_flare_only_increment",base_excludes_calibrated_response=True,
                frames=[dict(source_frame=FIRST+i,emitters=e) for i,e in enumerate(TARGETS)],dest_dir=str(out/"matched"),**GATES)


def sdk_outputs(directory):
    m=json.loads((directory/"manifest.json").read_text());arr=[]
    assert m["alpha"]=="straight" and m["storage"]=="float32" and m["rate"]=={"num":RATE[0],"den":RATE[1]} and m["gamut"]==0
    assert [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+N))
    for r in m["frames"]:
        p=directory/r["file"];assert p.stat().st_size==r["bytes"] and sha(p)==r["sha256"]
        a,h=sdk_read(p);assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==r["frame"] and (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==RATE
        arr.append(a)
    return m,np.stack(arr)


def words_sha(x):
    return hashlib.sha256(np.asarray(x,"<f4").tobytes()).hexdigest()


def panel(out,data,actual,truth,naive,stats):
    canvas=Image.new("RGB",(1200,690),"#111b25");d=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    d.text((16,8),"KIMO / Measured field-dependent lens emitter-response matching",font=title,fill="#eef5fa")
    d.text((16,44),"Real CC0 plates and known controlled optical residual. Actual dark, 12 RGB primary and 3 independent heldout captures.",font=body,fill="#adcad8")
    for i in range(2):
        y=94+i*255
        for j,(label,im) in enumerate([("Base with direct emitter cores",data["base"][i]),("Fixed-field response (wrong control)",naive[i]),
                ("Actual native matched residual",actual[i]),("Independent known control",truth[i])]):
            x=16+j*295;d.text((x,y-21),label,font=body,fill="#ebf1f7")
            canvas.paste(preview(im).resize((282,169),Image.Resampling.NEAREST),(x,y))
        d.text((16,y+186),f"Frame {FIRST+i} | authored visible emitters {len(TARGETS[i])}. Base already contains direct cores, not calibrated residual.",font=body,fill="#b7d8db")
    d.text((16,640),f"Native full tensor max error {stats['max_tensor_error']:.3g}; independent known control error {stats['max_known_control_error']:.3g}.",font=body,fill="#c0e7d7")
    d.text((16,664),"Display-only colors/checker; no guessed hidden detail, actual photographed calibration or generic lens optics claim.",font=body,fill="#a9c4d0")
    canvas.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();data=fixture(stock);manifests={}
    roles={"dark":data["dark"][None],**{f"corner{k}-primary{j}":data["primary"][k,j,None] for k in range(4) for j in range(3)},
           "heldout-a":data["holdout"][0,None],"heldout-b":data["holdout"][1,None],"pair":data["holdout"][2,None],
           "base":data["base"],"region":data["region"]}
    for role,images in roles.items():
        start,rate=(FIRST,RATE) if role in ("base","region") else (CAL_FRAME,CAL_RATE)
        path,words=author_clock(out/role,images,start,rate)
        assert np.array_equal(words.view("u4"),images.view("u4"));manifests[role]=path
    request=req(out,manifests)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    negative={};rows=[]
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,arg):
            dest=Path(arg["dest_dir"]);baseline=c("get_project");listing={p.name for p in out.iterdir()}
            old={p.name:sha(p) for p in dest.iterdir()} if dest.exists() else None
            try:c(TOOL,**arg)
            except KimoError as e:
                assert needle in str(e),(label,str(e));negative[label]=str(e)
            else:raise AssertionError("unexpected success "+label)
            assert c("get_project")==baseline and {p.name for p in out.iterdir()}==listing
            if old is not None:assert {p.name:sha(p) for p in dest.iterdir()}==old
        def role_replace(arg,role,new):
            if role.startswith("corner"):
                k,j=map(int,[role[6],role[-1]])
                arg["corners"][k]["primary_captures"][j]=new
            elif role.startswith("heldout-"):
                arg["heldout"][0 if role[-1]=="a" else 1]["capture"]=new
            elif role=="pair":arg["simultaneous_pair_capture"]=new
            elif role=="region":arg["repair_region"]=new
            else:arg[role]=new
        def modified(label,role,edit,frame=-1):
            arr=roles[role].copy();edit(arr[frame]);start,rate=(FIRST,RATE) if role in ("base","region") else (CAL_FRAME,CAL_RATE)
            p,_=author_clock(out/(label+"-input"),arr,start,rate)
            r=copy.deepcopy(request);r["dest_dir"]=str(out/("refused-"+label));role_replace(r,role,source(p));return r
        bad=copy.deepcopy(request);bad["dark"]["manifest_sha256"]="0"*64
        reject("manifest_hash","manifest SHA256 mismatch",bad)
        reject("base_contains_calibrated_response","base excludes the entire calibrated additive response",dict(request,base_excludes_calibrated_response=False))
        bad=copy.deepcopy(request);bad["heldout"][0]["capture"]=bad["corners"][0]["primary_captures"][0]
        reject("aliased_actual_calibration_roles","distinct actual canonical source directory",bad)
        bad=copy.deepcopy(request);bad["corners"][1]["position"]=[130.,12.]
        reject("wrong_field_corner_identity","exact ordered declared rectangular emitter field corners",bad)
        bad=copy.deepcopy(request);bad["corners"][0]["primary_strength_rgb"][0]=0.
        reject("invalid_primary_strength","positive individual RGB primary strengths",bad)
        bad=copy.deepcopy(request);bad["heldout"][0]["emitter"]["position"]=FIELD_MIN.tolist()
        reject("noninterior_heldout","separate interior mixed-color heldout",bad)
        bad=copy.deepcopy(request);bad["heldout"][1]["emitter"]["energy_rgb"]=bad["heldout"][0]["emitter"]["energy_rgb"].copy()
        reject("unreviewed_spectral_mix_diversity","distinguishable RGB mixtures",bad)
        reject("missing_heldout","four exact RGB field corners",dict(request,heldout=request["heldout"][:1]))
        bad=copy.deepcopy(request);bad["frames"][-1]["source_frame"]=FIRST
        reject("repeated_target_frame_identity","ordered target source frame identity",bad)
        reject("target_frame_count_mismatch","target base/region exact shot clock",dict(request,frames=request["frames"][:-1]))
        bad=copy.deepcopy(request);bad["frames"][0]["emitters"][0]["position"]=[200.,40.]
        reject("off_grid_emitter","outside reviewed calibrated field",bad)
        bad=copy.deepcopy(request);bad["frames"][0]["emitters"][0]["energy_rgb"][0]=.8
        reject("individual_energy_extrapolation","individual primary calibration range",bad)
        bad=copy.deepcopy(request);bad["frames"][0]["emitters"]=[A,A]
        reject("aggregate_energy_extrapolation","simultaneous-pair calibration range",bad)
        # Energy is still within reviewed individual/aggregate range,
        # but the actual normalized field corner response predicts
        # detector saturation; do not synthesize nonlinear extrapolation.
        bad=copy.deepcopy(request);bad["frames"][0]["emitters"]=[dict(position=FIELD_MIN.tolist(),energy_rgb=e["energy_rgb"]) for e in [A,B]]
        reject("predicted_detector_saturation","predicted combined detector increment exceeds reviewed unsaturated",bad)
        reject("underresolved_calibration_precision","normalized primary response exceeds reviewed precision",
               dict(request,max_uncertainty_abs=1e-9,max_uncertainty_relative=0.))
        y,x=43,70
        reject("negative_measured_response","below independently recorded dark",
               modified("negative-response","corner0-primary0",lambda a:a.__setitem__((y,x,0),data["dark"][y,x,0]-.01)))
        reject("recorded_clipped_response","saturation",modified("clipped","corner1-primary1",lambda a:a.__setitem__((y,x,1),SAT[1])))
        reject("nonopaque_calibration","exactly opaque",modified("partial-calibration","heldout-a",lambda a:a.__setitem__((y,x,3),.5)))
        for role,needle in [("heldout-a","single A"),("heldout-b","single B"),("pair","simultaneous pair")]:
            arg=modified("corrupt-"+role,role,lambda a:a.__setitem__((y,x,0),a[y,x,0]+.01))
            reject("actual_"+role+"_mismatch",needle+" heldout residual",arg)
        # Independent actual pair-only gate: pair model residual still
        # inside the separately looser heldout gate, but true measured
        # single A + single B vs actual pair acquisition must fail.
        bad=modified("pair-superposition","pair",lambda a:a.__setitem__((y,x,0),a[y,x,0]+.0001))
        bad["max_heldout_abs_error"]=.001
        reject("actual_pair_superposition_failure","measured optical superposition gate",bad)
        reject("partial_active_additive_base","active additive base must be exactly opaque",
               modified("partial-base","base",lambda a:a.__setitem__((y,x,3),.5),2))
        reject("noncanonical_repair_region","canonical opaque scalar RGB",
               modified("bad-region","region",lambda a:a.__setitem__((y,x,1),.123),2))
        z=data["region"].copy();z[...,:3]=0.
        zz,_=author_clock(out/"no-active-region",z,FIRST,RATE)
        reject("no_active_region","no active reviewed repair region",dict(request,repair_region=source(zz)))
        for role,wrong_rate,needle in [("corner0-primary0",(25,1),"same registered frame, clock"),("region",(25,1),"target base/region exact shot clock")]:
            path=out/(role+"-foreign-clock");path.mkdir()
            for old in manifests[role].parent.glob("*.exr"):(path/old.name).write_bytes(old.read_bytes())
            m=json.loads(manifests[role].read_text());m["rate"]={"num":wrong_rate[0],"den":wrong_rate[1]}
            mp=path/"manifest.json";mp.write_text(json.dumps(m)+"\n")
            arg=copy.deepcopy(request);role_replace(arg,role,source(mp))
            reject(role+"_clock_mismatch",needle,arg)
        c("set_limits",max_samples=100)
        try:reject("decoded_resource_budget","role-pixel work budget",request)
        finally:c("set_limits",max_samples=None)
        # Actual static source identity, same size and restored mtime.
        original=manifests["corner0-primary0"].parent/f"frame_{CAL_FRAME:08d}.exr";st=original.stat();old=original.read_bytes()
        altered=roles["corner0-primary0"][0].copy();altered[y,x,0]+=.125
        decoy=out/"same-stat-decoy.exr";sdk_write_clock(decoy,altered,CAL_FRAME,CAL_RATE);new=decoy.read_bytes()
        assert len(new)==len(old)
        try:
            original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
            reject("same_stat_calibration_source_pin","reviewed SHA256",request)
        finally:
            original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        # All calibration maps were snapshotted and validated before
        # target stage. Modify an already-consumed static original after
        # the first native output opens, and require final pin refusal.
        race_done=threading.Event();stop=threading.Event();race_errors=[]
        def race():
            try:
                end=time.monotonic()+90.
                while not stop.is_set() and time.monotonic()<end:
                    if any((p/f"frame_{FIRST:08d}.exr").exists() for p in out.glob(".kimo-verified-sequence-*")):
                        original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns));race_done.set();return
                    time.sleep(.005)
            except BaseException as e:race_errors.append(str(e))
        t=threading.Thread(target=race);t.start()
        try:
            reject("late_post_snapshot_calibration_source_race","reviewed SHA256",dict(request,dest_dir=str(out/"refused-race")))
            assert race_done.is_set() and not race_errors,(race_done.is_set(),race_errors)
        finally:
            stop.set();t.join();original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        baseline=c("get_project");rr=c(TOOL,**request);assert rr["published"] and c("get_project")==baseline
        assert rr["response_scope"]=="reviewed_flare_only_increment" and rr["alpha_mode"]=="straight"
        _,actual=sdk_outputs(out/"matched")
        assert rr["receipt"]["manifest_sha256"]==sha(out/"matched"/"manifest.json")
        ref,truth,wrong,measured,held,pair_error,oracle_rows=oracle(data)
        cm=rr["calibration_metrics"];assert cm["calibration_frame"]==CAL_FRAME
        assert len(cm["input_rgba_f32le_sha256"])==16
        assert cm["input_rgba_f32le_sha256"]["dark"]==words_sha(data["dark"])
        for i in range(4):
            for j in range(3):
                assert cm["input_rgba_f32le_sha256"][f"corner_{i}_primary_{j}"]==words_sha(data["primary"][i,j])
        for i,k in enumerate(["heldout_a","heldout_b","simultaneous_pair"]):
            assert cm["input_rgba_f32le_sha256"][k]==words_sha(data["holdout"][i])
            assert abs(cm["max_actual_heldout_residual"][i]-held[i])<1e-10
        assert abs(cm["max_actual_pair_superposition_residual"]-pair_error)<1e-10
        assert cm["validated_primary_rgb_channels"]==12*W*H*3
        assert cm["exact_zero_recorded_response_channels"]==int(np.count_nonzero(measured==0.))
        true_model_error=float(np.abs(measured-data["known"]).max())
        assert true_model_error<=cm["max_normalized_response_uncertainty"]+1e-12
        assert abs(cm["max_normalized_response"]-measured.max())<1e-10
        for i,img in enumerate(actual):
            row=rr["frame_metrics"][i];active=data["region"][i,...,0]>0.
            assert row["source_frame"]==FIRST+i and row["authored_emitters"]==len(TARGETS[i])
            err=float(np.abs(img.astype(float)-ref[i]).max());known=float(np.abs(img.astype(float)-truth[i]).max())
            assert err<2e-6 and known<2e-6,(i,err,known)
            assert np.array_equal(img[~active].view("u4"),data["base"][i,~active].view("u4"))
            assert np.array_equal(img[...,3].view("u4"),data["base"][i,...,3].view("u4"))
            assert row["active_pixels"]==oracle_rows[i]["active"] and row["protected_exact_pixels"]==oracle_rows[i]["protected"]
            assert abs(row["max_measured_added_response"]-oracle_rows[i]["max_measured_increment"])<1e-10
            changed=int(np.count_nonzero(np.any(img[...,:3].view("u4")!=data["base"][i,...,:3].view("u4"),axis=-1)))
            assert row["changed_rgb_pixels"]==changed
            assert row["base_rgba_f32le_sha256"]==words_sha(data["base"][i]) and row["region_rgba_f32le_sha256"]==words_sha(data["region"][i])
            assert row["output_rgba_f32le_sha256"]==words_sha(img)
            rows.append(dict(frame=FIRST+i,words=int(img.size),tensor_exact_words=int((img.view("u4")==ref[i].view("u4")).sum()),
                             max_tensor_error=err,max_known_control_error=known,oracle=oracle_rows[i],native=row))
        assert np.array_equal(actual[-1].view("u4"),data["base"][-1].view("u4"))
        assert rr["frame_metrics"][-1]["changed_rgb_pixels"]==0 and rr["frame_metrics"][-1]["exact_zero_increment_pixels"]==oracle_rows[-1]["active"]
        reject("existing_destination","already exists",request)
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ing=c("ingest_verified_exr_sequence",directory=str(out/"matched"),manifest_sha256=rr["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==N and c("verify_original_media")["verified"]==N
        for i,row in enumerate(ing["frames"]):assert row["decoded_straight_rgba_f32le_sha256"]==words_sha(actual[i])
        def replay(name):
            path=out/name
            r=c("export_scene_linear_exr_sequence",dest_dir=str(path),start_frame=0,frame_count=N,alpha_mode="associated")
            assert r["manifest_sha256"]==sha(path/"manifest.json") and r["transparent_canvas"]
            m=json.loads((path/"manifest.json").read_text());arr=[]
            for row in m["frames"]:
                p=path/row["file"];assert sha(p)==row["sha256"]
                a,_=sdk_read(p);arr.append(a)
            return np.stack(arr)
        replayed=replay("timeline-replay");warm=replay("timeline-warm-replay")
        exp=actual.copy();exp[...,:3]*=exp[...,3,None];exp[...,:3][exp[...,3]==0.]=0.
        replay_error=float(np.abs(replayed.astype(float)-exp).max())
        assert replay_error<2e-6 and np.array_equal(replayed.view("u4"),warm.view("u4"))
    stats=dict(native_words=sum(r["words"] for r in rows),exact_tensor_words=sum(r["tensor_exact_words"] for r in rows),
               max_tensor_error=max(r["max_tensor_error"] for r in rows),max_known_control_error=max(r["max_known_control_error"] for r in rows),
               independent_known_primary_model_error=true_model_error,max_actual_heldout_residual=float(max(held)),
               actual_pair_superposition_residual=pair_error,max_calibration_uncertainty=cm["max_normalized_response_uncertainty"],
               validated_primary_rgb_channels=cm["validated_primary_rgb_channels"],exact_zero_recorded_response_channels=cm["exact_zero_recorded_response_channels"],
               protected_exact_pixels=sum(r["native"]["protected_exact_pixels"] for r in rows),
               max_measured_hdr_increment=max(r["native"]["max_measured_added_response"] for r in rows),
               max_fixed_field_control_error=max(r["oracle"]["max_naive_fixed_field_error"] for r in rows),
               exact_no_emitter_words=int(actual[-1].size),negative_requests=len(negative),verified_ingest_frames=N,
               timeline_replay_max_associated_error=replay_error,warm_replay_exact_words=int(warm.size))
    panel(out,data,actual,truth,wrong,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,static_clock=CAL_RATE,target_clock=RATE,
               field_min_xy=FIELD_MIN.tolist(),field_max_xy=FIELD_MAX.tolist(),corners=CORNERS.tolist(),strengths=STRENGTH.tolist(),
               saturation=SAT.tolist(),heldout_emitters=[A,B],target_emitters=TARGETS,gates=GATES,stats=stats,
               rows=rows,native_receipt=rr,negative=negative,files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(stats,indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

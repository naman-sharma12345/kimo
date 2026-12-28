#!/usr/bin/env python3
"""Native measured RGB grain matching on CC0 footage with independent statistics.

Calibration captures are independently NumPy-authored controlled neutral
flats, not real acquired camera measurements. Distinct intermediate heldout
noise is never fitted. True Gaussian innovations, independent stationary
two-tap spatial model, independently computed full matrix moments; new
stock pictures and neutral witnesses are evaluated after actual SDK reopen.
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

W,H,N,NOUT=128,80,12,4
FIRST=901
FIRSTS={"low_flat":601,"high_flat":701,"heldout_flat":801,"target":FIRST,"amplitude_mask":FIRST}
LEVELS=(0.,2.,.73)
READ=np.array([[.0004,.00008,-.00004],[.00008,.0003,.00005],[-.00004,.00005,.00045]],np.float64)
SHOT=np.array([[.0016,.0003,.00015],[.0003,.0012,.00018],[.00015,.00018,.0019]],np.float64)
RHO=(.22,-.13)
LAGS=[(1,0),(0,1),(1,1),(-1,1),(2,0),(0,2),(3,0),(0,3)]
GATES=dict(max_frame_mean=.0018,max_covariance_error=.045,max_spatial_error=.045,max_temporal_error=.045,
           max_fixed_pattern_error=.12,max_stationarity_error=.13,max_kurtosis_error=.23)
TOOL="match_verified_camera_grain_sequence"
SEED=0x5734abc9


def rgb_cov(level):
    return READ+level*SHOT


def opaque(rgb):
    return np.concatenate([np.asarray(rgb,np.float32),np.ones((*rgb.shape[:-1],1),np.float32)],axis=-1)


def gauss_stack(level,seed,count=N,rho=RHO,variance=1.,lag2=False,temporal=False,fixed=False,quadrant=False,flicker=False,mean_shift=0.):
    rng=np.random.default_rng(seed)
    cx,sx=np.cos(.5*np.arcsin(2*rho[0])),np.sin(.5*np.arcsin(2*rho[0]))
    cy,sy=np.cos(.5*np.arcsin(2*rho[1])),np.sin(.5*np.arcsin(2*rho[1]))
    extra=2 if temporal else 0
    z=rng.normal(size=(count+extra,H+1,W+1,3))
    v=cy*(cx*z[:,1:,1:]+sx*z[:,1:,:-1])+sy*(cx*z[:,:-1,1:]+sx*z[:,:-1,:-1])
    if lag2:
        v=(v+.32*np.roll(v,2,axis=2))/np.sqrt(1+.32**2)
    if temporal:
        # Positive lag1 and negative lag2 can partially cancel in the
        # temporal-mean statistic; measuring explicit lags is essential.
        v=(v[2:]+.45*v[1:-1]-.35*v[:-2])/np.sqrt(1+.45**2+.35**2)
    if fixed:
        shared=rng.normal(size=(1,H,W,3))
        v=.85*v+np.sqrt(1-.85**2)*shared
    if quadrant:
        v[:,:H//2,:W//2]*=1.42
        v[:,H//2:,W//2:]*=.78
    if flicker:
        v[::2]*=1.25;v[1::2]*=.78
    mat=np.linalg.cholesky(variance*rgb_cov(level))
    return opaque(level+mean_shift+np.einsum("...j,ij->...i",v,mat))


def targets(stock):
    plate.W,plate.H=W,H
    images=[];masks=[]
    for i in range(NOUT):
        rgb=.9*plate.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.9+.36*i)+.04
        # Flat witness strips, real moving stock below, plus signed/HDR
        # scene-light values inside and outside the grain amplitude region.
        rgb[0:12,:W//3]=.12;rgb[0:12,W//3:2*W//3]=.7;rgb[0:12,2*W//3:]=1.4
        rgb[18:23,14:30]=[-.12,.52,.41]
        rgb[18:23,95:112]=[2.3,1.15,.8]
        rgb[0,0]=[-0.,4.,-3.]
        mask=np.ones((H,W),np.float32)
        mask[:,:7]=0.;mask[:,-7:]=0.;mask[-7:]=0.
        mask[32:56,45:72]=0.;mask[30:32,45:72]=.5;mask[56:58,45:72]=.5
        mask[30:58,43:45]=.5;mask[30:58,72:74]=.5
        images.append(opaque(rgb));masks.append(opaque(np.repeat(mask[:,:,None],3,axis=2)))
    return np.stack(images),np.stack(masks)


def fixture(stock):
    target,mask=targets(stock)
    return {"low_flat":gauss_stack(LEVELS[0],34001),"high_flat":gauss_stack(LEVELS[1],34002),
            "heldout_flat":gauss_stack(LEVELS[2],34003),"target":target,"amplitude_mask":mask}


def pair_cov(a,b):
    a=a.reshape(-1,3).astype(np.float64);b=b.reshape(-1,3).astype(np.float64)
    a=a-a.mean(axis=0);b=b-b.mean(axis=0)
    return a.T@b/len(a)


def spatial_pair(v,dx,dy):
    x0=max(0,-dx);x1=min(v.shape[2],v.shape[2]-dx)
    y0=max(0,-dy);y1=min(v.shape[1],v.shape[1]-dy)
    return v[:,y0:y1,x0:x1],v[:,y0+dy:y1+dy,x0+dx:x1+dx]


def independent_stats(img,level):
    v=img[...,:3].astype(float)-level
    means=v.mean(axis=(1,2));all_mean=means.mean(axis=0)
    centered=v-all_mean
    c=pair_cov(v,v)
    spatial=np.array([pair_cov(*spatial_pair(v,dx,dy)) for dx,dy in LAGS])
    temporal=np.array([pair_cov(v[:-i],v[i:]) for i in (1,2)])
    fixed=len(v)*pair_cov(v.mean(axis=0),v.mean(axis=0))
    frame_cov=np.array([pair_cov(f,f) for f in v])
    q=[v[:,:H//2,:W//2],v[:,:H//2,W//2:],v[:,H//2:,:W//2],v[:,H//2:,W//2:]]
    quadrant=np.array([pair_cov(f,f) for f in q])
    return dict(mean_rgb=all_mean,max_frame_mean=float(np.abs(means).max()),covariance=c,
                spatial_lag_covariances=spatial,temporal_lag_covariances=temporal,
                frame_count_scaled_per_pixel_mean_covariance=fixed,marginal_kurtosis=(centered**4).mean(axis=(0,1,2))/np.diag(c)**2,
                frame_means_rgb=means,frame_covariances=frame_cov,quadrant_covariances=quadrant)


def normerr(a,b,c):
    return float(np.max(np.abs(a-b)/np.sqrt(np.outer(np.diag(c),np.diag(c)))))


def normalized(arr,active):
    v=arr[active];u=v.mean(axis=0);c=pair_cov(v,v);kurt=((v-u)**4).mean(axis=0)/np.diag(c)**2
    lag_cov=[]
    for dx,dy in LAGS:
        a,b=spatial_pair(arr,dx,dy)
        ma,mb=spatial_pair(active[...,None],dx,dy);ok=ma[...,0]&mb[...,0]
        lag_cov.append(pair_cov(a[ok],b[ok]))
    time=[]
    for l in (1,2):
        ok=active[:-l]&active[l:];time.append(pair_cov(arr[:-l][ok],arr[l:][ok]))
    return u,c,kurt,np.array(lag_cov),np.array(time)


def independent_output(images,mask,actual):
    target=images[...,:3].astype(np.float64)
    actual=np.array(actual)
    amp=mask[...,0].astype(float)
    active=amp>0
    s=np.einsum("...j,j->...",target,np.array([.2126,.7152,.0722]))
    delta=actual[...,:3].astype(float)-target
    noise=np.zeros_like(delta)
    noise[active]=delta[active]/amp[active,None]
    c=READ+s[...,None,None]*SHOT
    whitened=np.zeros_like(noise)
    whitened[active]=np.linalg.solve(np.linalg.cholesky(c[active]),noise[active][...,None])[...,0]
    mean,c,kurt,space,time=normalized(whitened,active)
    expected=np.eye(3)
    target_lag=np.array([RHO[0],RHO[1],RHO[0]*RHO[1],RHO[0]*RHO[1],0.,0.,0.,0.])
    err_cov=float(np.abs(c-expected).max())
    err_spatial=float(np.abs(space-target_lag[:,None,None]*expected).max())
    err_temporal=float(np.abs(time).max())
    assert np.abs(mean).max()<.035 and err_cov<.045 and err_spatial<.05 and err_temporal<.05
    assert np.abs(kurt-3.).max()<.25
    assert np.array_equal(actual[~active].view("u4"),images[~active].view("u4"))
    assert np.all(actual[...,3]==1.) and actual[:,:,:,:3].min()<0. and actual[:,:,:,:3].max()>1.
    return dict(whitened_mean=mean.tolist(),whitened_covariance=c.tolist(),whitened_kurtosis=kurt.tolist(),
                spatial_lag_whitened_covariance=space.tolist(),temporal_lag_whitened_covariance=time.tolist(),
                max_mean_error=float(np.abs(mean).max()),max_covariance_error=err_cov,max_spatial_error=err_spatial,
                max_temporal_error=err_temporal,active_pixels=int(active.sum()),exact_protected_pixels=int((~active).sum()),
                measured_max_abs_noise=float(np.abs(delta).max()),native_float_words=int(actual.size))


def write_roles(out,frames):
    src=out/"reviewed-inputs";src.mkdir();result={}
    for role,image in frames.items():
        m,_,_=author(src/role,list(image),first=FIRSTS[role])
        result[role]={"directory":str(m.parent),"manifest_sha256":sha(m)}
    return result


def output_files(d):
    m=json.loads((d/"manifest.json").read_text())
    assert m["storage"]=="float32" and m["alpha"]=="straight" and m["rate"]=={"num":RATE[0],"den":RATE[1]}
    result=[]
    for j,row in enumerate(m["frames"]):
        p=d/row["file"];v,h=sdk_read(p)
        assert sha(p)==row["sha256"] and p.stat().st_size==row["bytes"]
        assert h["kimoPlateFrame"]==FIRST+j and h["kimoAlphaMode"]=="straight"
        assert h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1]
        result.append(v)
    return np.stack(result)


def panel(out,frames,actual,stats):
    im=Image.new("RGB",(1040,650),"#111a25");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=23);text=ImageFont.load_default(size=15)
    d.text((18,10),"KIMO / Measured camera-grain matching",font=title,fill="#e4f1f8")
    d.text((18,42),"Controlled independent flat captures; actual CC0 stock and flat witnesses; no camera-specific grain acquisition claim.",font=text,fill="#a7c5d6")
    for k,i in enumerate((0,1)):
        y=94+k*243
        original=frames["target"][i]
        delta=np.clip(.5+7*(actual[i]-original),0,1);delta[...,3]=1
        for j,(label,v) in enumerate([("Original target",original),("Native matched grain",actual[i]),("Measured difference x7 (display only)",delta)]):
            x=18+j*341;d.text((x,y-21),label,font=text,fill="#e1edf4")
            im.paste(plate.display(v).resize((326,204),Image.Resampling.NEAREST),(x,y))
    d.text((18,591),f"Protected exterior: {stats['exact_protected_pixels']:,} pixels exact | max covariance error {stats['max_covariance_error']:.3g}",font=text,fill="#a8e6d6")
    d.text((18,617),f"Whitened spatial lag error {stats['max_spatial_error']:.3g}; temporal lag error {stats['max_temporal_error']:.3g}. Signed HDR retained in actual EXRs.",font=text,fill="#a8e6d6")
    im.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();frames=fixture(stock);inputs=write_roles(out,frames)
    req=dict(inputs=inputs,dest_dir=str(out/"native"),low_level=LEVELS[0],high_level=LEVELS[1],heldout_level=LEVELS[2],seed=f"{SEED:016x}",**GATES)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    refusals={}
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
        def variant(label,role,pictures,first=None):
            p,_,_=author(out/("altered-"+label),list(pictures),first=FIRSTS[role] if first is None else first)
            arg=copy.deepcopy(req);arg["dest_dir"]=str(out/("refused-"+label))
            arg["inputs"][role]={"directory":str(p.parent),"manifest_sha256":sha(p)}
            return arg
        reject("invalid_seed","16 lowercase hexadecimal",dict(req,seed="0xBAD"))
        bad=copy.deepcopy(req);bad["inputs"]["low_flat"]["manifest_sha256"]="0"*64
        reject("bad_manifest","manifest SHA",bad)
        bad=copy.deepcopy(req);bad["inputs"]["heldout_flat"]=bad["inputs"]["low_flat"]
        reject("calibration_role_alias","different actual canonical",bad)
        bad=frames["low_flat"].copy();bad[1]=bad[0]
        reject("duplicate_capture","repeats decoded calibration",variant("duplicate","low_flat",bad))
        reject("wrong_target_mask_clock","exact matching source frame",variant("clock","amplitude_mask",frames["amplitude_mask"],FIRST+1))
        reject("neutral_mean_error","flat mean drift",variant("mean","low_flat",gauss_stack(0.,34101,mean_shift=.018)))
        reject("nonphysical_shot_cov","signal-dependent shot",variant("negative-shot","high_flat",gauss_stack(2.,34102,variance=.02)))
        reject("heldout_wrong_covariance","heldout signal-dependent covariance",variant("holdout-cov","heldout_flat",gauss_stack(.73,34103,variance=1.3)))
        reject("unsupported_spatial_lag","spatial lag",variant("lag2","heldout_flat",gauss_stack(.73,34104,lag2=True)))
        reject("unshared_spatial_correlation","spatial lag",variant("high-spatial","high_flat",gauss_stack(2.,34105,rho=(-.18,-.13))))
        reject("temporally_correlated","temporal lag",variant("temporal","heldout_flat",gauss_stack(.73,34106,temporal=True)))
        reject("persistent_fixed_pattern","fixed-pattern",variant("fixed","heldout_flat",gauss_stack(.73,34107,fixed=True)))
        reject("spatially_nonstationary","nonstationary quadrant",variant("quadrant","heldout_flat",gauss_stack(.73,34108,quadrant=True)))
        reject("variance_flicker","nonstationary frame",variant("flicker","heldout_flat",gauss_stack(.73,34109,flicker=True)))
        bad=frames["target"].copy();bad[-1,22,31,:3]=9.
        reject("late_active_out_of_range","outside measured calibration range",variant("support","target",bad))
        bad=frames["amplitude_mask"].copy();bad[-1,22,31,1]=.25
        reject("late_invalid_mask","exact grayscale",variant("mask","amplitude_mask",bad))
        bad=frames["amplitude_mask"].copy();bad[-1,22,31,3]=.5
        reject("late_nonopaque","alpha must be exactly one",variant("alpha","amplitude_mask",bad))
        source=Path(inputs["target"]["directory"])/f"frame_{FIRST+NOUT-1:08d}.exr";old=source.read_bytes();st=source.stat()
        decoy=frames["target"][-1].copy();decoy[4,4,0]+=.13
        try:
            sdk_write(source,decoy,FIRST+NOUT-1);assert source.stat().st_size==st.st_size
            os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns));reject("same_stat_source_decoy","reviewed SHA256",req)
        finally:
            source.write_bytes(old);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        before=c("get_project");r=c(TOOL,**req);assert c("get_project")==before and r["published"]
        actual=output_files(out/"native")
        reject("occupied_destination","already exists",req)
        # Independent NumPy measurements from all actual controlled flat
        # capture words, not merely theoretical matrix identities.
        oracle_stats=[]
        for role,level,row in zip(("low_flat","high_flat","heldout_flat"),LEVELS,r["calibration"]):
            ref=independent_stats(frames[role],level)
            for key,v in ref.items():
                assert np.max(np.abs(np.asarray(row["measurement"][key])-v))<2e-10,(role,key)
            oracle_stats.append(ref)
        m=r["model"]
        fit_shot=(oracle_stats[1]["covariance"]-oracle_stats[0]["covariance"])/(LEVELS[1]-LEVELS[0])
        fit_read=oracle_stats[0]["covariance"]-LEVELS[0]*fit_shot
        assert np.max(np.abs(fit_read-m["read_covariance"]))<2e-12 and np.max(np.abs(fit_shot-m["shot_covariance_per_unit"]))<2e-12
        assert normerr(fit_read,READ,READ)<.035 and normerr(fit_shot,SHOT,SHOT)<.035
        assert np.abs(np.array(m["rho_horizontal_vertical"])-RHO).max()<.02
        stats=independent_output(frames["target"],frames["amplitude_mask"],actual)
        assert sum(row["exact_protected_pixels"] for row in r["frame_metrics"])==stats["exact_protected_pixels"]
        assert sum(row["active_pixels"] for row in r["frame_metrics"])==stats["active_pixels"]
        assert r["receipt"]["manifest_sha256"]==sha(out/"native"/"manifest.json")
        repeat=c(TOOL,**dict(req,dest_dir=str(out/"repeat")));repeated=output_files(out/"repeat")
        assert repeat["model"]==m and np.array_equal(repeated.view("u4"),actual.view("u4"))
        change=c(TOOL,**dict(req,dest_dir=str(out/"changed-seed"),seed=f"{SEED+1:016x}"))
        changed=output_files(out/"changed-seed");active=frames["amplitude_mask"][...,0]>0
        assert change["model"]==m and np.array_equal(changed[~active].view("u4"),actual[~active].view("u4"))
        assert np.any(changed[active].view("u4")!=actual[active].view("u4"))
        arg=variant("different-independent-holdout","heldout_flat",gauss_stack(.73,34111))
        arg["dest_dir"]=str(out/"different-heldout");hr=c(TOOL,**arg)
        assert np.array_equal(output_files(out/"different-heldout").view("u4"),actual.view("u4"))
        for key in ("read_covariance","shot_covariance_per_unit","rho_horizontal_vertical"):assert hr["model"][key]==m[key]
        assert c("get_project")==before
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1])
        c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,
                                            "tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ingest=c("ingest_verified_exr_sequence",directory=str(out/"native"),manifest_sha256=r["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ingest["frames"])==NOUT and c("verify_original_media")["verified"]==NOUT
    panel(out,frames,actual,stats)
    stats.update(read_covariance_truth_error=normerr(fit_read,READ,READ),shot_covariance_truth_error=normerr(fit_shot,SHOT,SHOT),
                 rho_truth_error=float(np.abs(np.array(m["rho_horizontal_vertical"])-RHO).max()),seed_repeat_exact_words=int(actual.size),
                 changed_heldout_exact_words=int(actual.size),verified_import_frames=NOUT,negative_requests=len(refusals))
    report={"binary_sha256":sha(binary),"sdk":OpenEXR.__version__,"stock_provenance":PROVENANCE,
            "controlled_truth":{"read_covariance":READ.tolist(),"shot_covariance_per_unit":SHOT.tolist(),"rho":RHO},
            "stats":stats,"native_result":r,"refusals":refusals,
            "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k not in ("native_result","files_sha256")},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

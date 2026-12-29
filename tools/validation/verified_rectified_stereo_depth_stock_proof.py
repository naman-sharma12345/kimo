#!/usr/bin/env python3
"""Actual native rectified integer stereo depth and known-band matte proof.

Independent brute-window direct RGB SAD for every actual decoded source
candidate, true per-view validity, native-independent horizontal texture
and reciprocal matching; actual controlled CC0 foreground/backing
camera derivatives have known world disparities and view-specific
occlusion, with no claim of photographed real stereo calibration.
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
from numpy.lib.stride_tricks import sliding_window_view
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as stock_helper
from verified_mesh_warp_stock_proof import author,PROVENANCE,RATE,sha,sdk_read,sdk_write,preview

TOOL="measure_verified_rectified_stereo_depth_sequence"
W,H,N,FIRST=160,96,3,2001
D_BG,D_FG=4,12
CHANNELS=["Z","D","VALID","COST","MARGIN","MATTE"]
PARAM=dict(rectification_profile="parallel_common_focal_equal_principal_point_horizontal",
           rate_num=RATE[0],rate_den=RATE[1],common_focal_px=800.,baseline_meters=.06,
           disparity_min_px=2,disparity_max_px=14,window_radius=2,max_mean_abs_error=1e-5,
           min_horizontal_texture=.002,min_center_horizontal_texture=.002,min_uniqueness_margin=.001,uniqueness_ratio=.65,
           min_valid_fraction=.15,band_near_m=3.9,band_far_m=4.1)


def rgba(rgb,a=1.):
    return np.dstack((rgb,np.broadcast_to(a,rgb.shape[:-1]))).astype(np.float32)


def fixture(stock):
    # Wider actual stock texture source, not edge padding: the two
    # rectified camera crops have independently provided overscan data.
    overscan=W+20;stock_helper.W=overscan;stock_helper.H=H
    yy,xx=np.mgrid[:H,:overscan];x=xx+.5;y=yy+.5
    result={k:[] for k in ["left","right","left_validity","right_validity","truth_left","truth_right","flat_left","periodic_left","physical_occluded_left"]}
    for i in range(N):
        bg=stock_helper.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.75+.39*i).astype(float)*1.10
        fg=stock_helper.stock_frame(stock,"mthood.webm" if i%2==0 else "speedboat.webm",1.16+.26*i).astype(float)*.78
        # Controlled small unique fiducial texture on actual stock, so
        # repeated/flat regions are deliberate real ambiguity evidence,
        # not an assumption about naturally untextured sky.
        rng=np.random.default_rng(42381+i)
        bg+=(rng.random(bg.shape)-.5)*.095;fg+=(rng.random(fg.shape)-.5)*.12
        fg+=np.array([.035,.015,.02])
        # Authored foreground solid silhouette; each view picks the
        # actually visible nearest layer from complete separate stock.
        center=68.+i*5.+5.*np.sin(y*.12+i*.4)
        fmask=(np.abs(x-center)<17.)&(y>8.)&(y<87.)
        fmask|=((x-(103.+3*i))**2/9.**2+(y-67.)**2/10.**2)<1.
        flat=(x>20.)&(x<49.)&(y>13.)&(y<47.)
        period=(x>109.)&(x<151.)&(y>12.)&(y<43.)
        bg[flat]=[.2,.27,.34]
        bg[period]=np.where((xx[period]%2)[:,None]==0,[.14,.25,.38],[.52,.32,.16])
        bg[(x>13.)&(x<19.)&(y>62.)&(y<71.),1]=-.18
        bg[(x>32.)&(x<35.)&(y>53.)&(y<56.),0]+=2.1
        def view(shift_bg,shift_fg):
            back=bg[:,shift_bg:shift_bg+W];front=fg[:,shift_fg:shift_fg+W]
            select=fmask[:,shift_fg:shift_fg+W]
            img=np.where(select[...,None],front,back)
            return rgba(img),np.where(select,D_FG,D_BG),select
        l,dl,fl=view(0,0);r,dr,fr=view(D_BG,D_FG)
        # Independent actual per-view review/coverage holes. Nonvalid
        # picture words intentionally include signed HDR hidden RGB and
        # partial alpha, never candidates to match.
        lv=np.ones((H,W));rv=np.ones((H,W))
        lv[49:55,20+i:27+i]=0.;rv[60:66,94-i:101-i]=0.
        l[lv==0.]=[-0.,-95.,110.,0.];r[rv==0.]=[-.25,69.,-84.,.4]
        xc=np.arange(W)[None,:].repeat(H,axis=0);xr=xc-dl
        yy0=np.arange(H)[:,None]
        reciprocal_truth=(xr>=0)&(xr<W)
        xclip=np.clip(xr,0,W-1)
        reciprocal_truth&=(dr[yy0,xclip]==dl)
        physical_occ=(xr>=0)&(xr<W)&~reciprocal_truth
        result["left"].append(l);result["right"].append(r)
        result["left_validity"].append(rgba(np.repeat(lv[...,None],3,axis=-1)))
        result["right_validity"].append(rgba(np.repeat(rv[...,None],3,axis=-1)))
        result["truth_left"].append(dl);result["truth_right"].append(dr)
        result["flat_left"].append(flat[:,:W]&~fl);result["periodic_left"].append(period[:,:W]&~fl)
        result["physical_occluded_left"].append(physical_occ)
    return {k:np.stack(v) for k,v in result.items()}


def direct_oracle(left,right,lv,rv,param=PARAM,center_gate=True):
    # Direct brute window operations on actual F32 source words.
    # No summed-area or optimized native cost reuse. Each candidate
    # difference and local horizontal texture are averaged explicitly.
    r=param["window_radius"];side=2*r+1;d0=param["disparity_min_px"];d1=param["disparity_max_px"];ds=np.arange(d0,d1+1)
    a=left[...,:3].astype(float);b=right[...,:3].astype(float)
    valid_a=lv[...,0]==1.;valid_b=rv[...,0]==1.
    wa=sliding_window_view(a,(side,side),axis=(0,1));wb=sliding_window_view(b,(side,side),axis=(0,1))
    va=sliding_window_view(valid_a,(side,side)).all(axis=(-1,-2));vb=sliding_window_view(valid_b,(side,side)).all(axis=(-1,-2))
    ca=np.full((len(ds),H,W),np.inf);cb=ca.copy()
    for i,d in enumerate(ds):
        good=va[:,d:]&vb[:,:-d]
        cost=np.abs(wa[:,d:]-wb[:,:-d]).mean(axis=(-1,-2,-3))
        val=np.where(good,cost,np.inf)
        ca[i,r:H-r,r+d:W-r]=val;cb[i,r:H-r,r:W-r-d]=val
    def view(c,w,v,pixels):
        full=np.isfinite(c).all(axis=0)
        ix=c.argmin(axis=0);best=np.take_along_axis(c,ix[None],axis=0)[0]
        second=np.partition(c,1,axis=0)[1]
        margin=np.zeros((H,W));margin[full]=second[full]-best[full]
        texture=np.full((H,W),-1.)
        texture[r:H-r,r:W-r]=np.where(v,np.abs(np.diff(w,axis=-1)).mean(axis=(-1,-2,-3)),-1.)
        textured=full&(texture>=param["min_horizontal_texture"])
        local=np.full((H,W),-1.)
        adjacent=np.abs(pixels[:,1:]-pixels[:,:-1]).mean(axis=-1)
        local[:,1:-1]=np.minimum(adjacent[:,:-1],adjacent[:,1:])
        center_textured=textured&(local>=param["min_center_horizontal_texture"]) if center_gate else textured
        fit=center_textured&(best<=param["max_mean_abs_error"])
        with np.errstate(invalid="ignore"):
            unique=fit&(margin>=param["min_uniqueness_margin"])&(best<=param["uniqueness_ratio"]*second)
        return dict(full=full,texture=texture,textured=textured,center=local,center_textured=center_textured,fit=fit,unique=unique,d=ds[ix],best=best,margin=margin)
    a=view(ca,wa,va,a);b=view(cb,wb,vb,b)
    x=np.arange(W)[None,:];y=np.arange(H)[:,None];xr=x-a["d"]
    at=np.clip(xr,0,W-1);known=a["unique"]&(xr>=0)&(xr<W)&b["unique"][y,at]&(b["d"][y,at]==a["d"])
    depth=np.zeros((H,W));depth[known]=(param["common_focal_px"]*param["baseline_meters"])/a["d"][known]
    band=known&(depth>=param["band_near_m"])&(depth<=param["band_far_m"])
    raw=np.stack((depth,np.where(known,a["d"],0.),known,np.where(known,a["best"],0.),
                  np.where(known,a["margin"],0.),band),axis=-1).astype(np.float32)
    metrics=dict(valid_pixels=int(known.sum()),unknown_pixels=int((~known).sum()),
                 unknown_candidate_support=int((~a["full"]).sum()),unknown_texture=int((a["full"]&~a["textured"]).sum()),
                 unknown_center_texture=int((a["textured"]&~a["center_textured"]).sum()),unknown_residual=int((a["center_textured"]&~a["fit"]).sum()),unknown_uniqueness=int((a["fit"]&~a["unique"]).sum()),
                 unknown_reciprocal=int((a["unique"]&~known).sum()),right_qualified_pixels=int(b["unique"].sum()),
                 selected_band_pixels=int(band.sum()),min_accepted_disparity=int(a["d"][known].min()) if known.any() else None,
                 max_accepted_disparity=int(a["d"][known].max()) if known.any() else None,
                 max_direct_accepted_cost=float(max(a["best"][known].max(),b["best"][y,at][known].max())) if known.any() else 0.,
                 min_direct_accepted_margin=float(min(a["margin"][known].min(),b["margin"][y,at][known].min())) if known.any() else None,
                 min_direct_accepted_texture=float(min(a["texture"][known].min(),b["texture"][y,at][known].min())) if known.any() else None,
                 min_direct_accepted_center_texture=float(min(a["center"][known].min(),b["center"][y,at][known].min())) if known.any() else None)
    assert metrics["unknown_pixels"]==sum(metrics[k] for k in ("unknown_candidate_support","unknown_texture","unknown_center_texture","unknown_residual","unknown_uniqueness","unknown_reciprocal"))
    return raw,metrics


def source(p):
    return dict(directory=str(p.parent),manifest_sha256=sha(p))


def req(out,m):
    return dict(left=source(m["left"]),right=source(m["right"]),left_validity=source(m["left_validity"]),
                right_validity=source(m["right_validity"]),dest_dir=str(out/"depth"),**PARAM)


def words_sha(x):
    return hashlib.sha256(np.asarray(x,"<f4").tobytes()).hexdigest()


def raw_outputs(directory):
    m=json.loads((directory/"manifest.json").read_text())
    assert m["schema"]=="kimo.verified_rectified_stereo_utility.1" and m["index_camera"]=="left" and m["domain"]=="raw_non_color_utility"
    assert m["channels"]==CHANNELS and m["interleaved_f32le_hash_order"]==CHANNELS and m["rate"]=={"num":RATE[0],"den":RATE[1]}
    assert [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+N))
    a=[]
    for r in m["frames"]:
        p=directory/r["file"];assert p.stat().st_size==r["bytes"] and sha(p)==r["sha256"]
        with OpenEXR.File(str(p),separate_channels=True) as f:
            h=f.header();c=f.channels()
            assert set(c)==set(CHANNELS) and "chromaticities" not in h and "whiteLuminance" not in h
            assert h["name"] in ("data-aov",b"data-aov") and h["kimoPlateFrame"]==r["frame"] and (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==RATE
            assert all(c[k].pixels.dtype==np.float32 and c[k].pixels.shape==(H,W) for k in CHANNELS)
            img=np.stack([c[k].pixels for k in CHANNELS],axis=-1)
        assert words_sha(img)==r["interleaved_raw_f32le_sha256"];a.append(img)
    return m,np.stack(a)


def matte_outputs(directory):
    m=json.loads((directory/"manifest.json").read_text());a=[]
    assert m["alpha"]=="straight" and m["storage"]=="float32" and m["rate"]=={"num":RATE[0],"den":RATE[1]}
    assert [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+N))
    for r in m["frames"]:
        p=directory/r["file"];assert p.stat().st_size==r["bytes"] and sha(p)==r["sha256"]
        img,h=sdk_read(p)
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==r["frame"]
        a.append(img)
    return m,np.stack(a)


def panel(out,data,actual,matte,stats):
    canvas=Image.new("RGB",(1200,690),"#111a24");draw=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    draw.text((16,8),"KIMO / Verified rectified stereo depth and known-band matte",font=title,fill="#edf5fa")
    draw.text((16,44),"Actual CC0 controlled stereo plates; explicit unknowns, integer disparities, no guessed depth or hole filling.",font=body,fill="#b1cbd9")
    for i in range(2):
        y=94+i*255;raw=actual[i];valid=raw[...,2]==1.;d=raw[...,1]
        # Display-only known-depth colors, unknown checker.
        depth_rgb=np.zeros((H,W,3),np.float32);depth_rgb[d==D_BG]=[.08,.3,.95];depth_rgb[d==D_FG]=[.95,.45,.09]
        depth=rgba(depth_rgb,valid.astype(np.float32))
        pics=[("Actual rectified left",data["left"][i]),("Actual rectified right",data["right"][i]),
              ("Native measured depth (valid only)",depth),("Known foreground-band matte",matte[i])]
        for j,(label,img) in enumerate(pics):
            x=16+j*295;draw.text((x,y-21),label,font=body,fill="#e5f1f5")
            canvas.paste(preview(img).resize((282,169),Image.Resampling.NEAREST),(x,y))
        draw.text((16,y+186),f"Frame {FIRST+i} | blue: 12m background, orange: 4m foreground; checker = explicit UNKNOWN, never fake far depth.",font=body,fill="#b4d5d9")
    draw.text((16,640),f"Accepted {stats['accepted_pixels']:,}; unknown {stats['unknown_pixels']:,}; center guard rejected {stats['baseline_wrong_pixels']} controlled wrong hypotheses (before guard).",font=body,fill="#c5e6d8")
    draw.text((16,665),"Display colors/checker only. Actual integer disparity hypothesis with reviewed rectification, not inferred photographic geometry.",font=body,fill="#aac7d1")
    canvas.save(out/"comparison.png")



def ambiguity_panel(out,data,actual,strict):
    # Explicitly display the controlled false-match counterexample, not
    # only a pretty positive. The baseline is independently calculated;
    # primary and boundary-reviewed results are actual native SDK words.
    i=0
    before,_=direct_oracle(*(data[k][i] for k in ["left","right","left_validity","right_validity"]),center_gate=False)
    wrong=(before[...,2]==1)&(before[...,1]!=data["truth_left"][i])
    coords=np.argwhere(wrong)
    assert len(coords)>0 and np.all(actual[i][wrong,2]==0.)
    y0,x0=np.maximum(coords.min(axis=0)-12,0);y1,x1=np.minimum(coords.max(axis=0)+13,[H,W])
    def display_depth(r,bad=None):
        q=np.zeros((H,W,3),np.float32);q[r[...,1]==D_BG]=[.08,.3,.95];q[r[...,1]==D_FG]=[.95,.45,.09]
        if bad is not None:q[bad]=[1.,.015,.01]
        return rgba(q,r[...,2])
    pictures=[("Actual left stock ROI",data["left"][i]),("Brute patch-only baseline",display_depth(before,wrong)),
              ("Actual native center gate",display_depth(actual[i])),("Actual native reviewed boundary",display_depth(strict[i]))]
    canvas=Image.new("RGB",(1200,460),"#111a24");draw=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    draw.text((16,8),"Controlled mixed-surface stereo counterexample",font=title,fill="#edf5fa")
    draw.text((16,43),"A flat background center can borrow a foreground edge and produce a convincing reciprocal but wrong integer patch match.",font=body,fill="#b1cbd9")
    for j,(label,img) in enumerate(pictures):
        xx=16+j*295;draw.text((xx,87),label,font=body,fill="#ebf1f7")
        canvas.paste(preview(img[y0:y1,x0:x1]).resize((282,282),Image.Resampling.NEAREST),(xx,109))
    draw.text((16,402),f"Red = {int(wrong.sum())} actual known wrong patch hypotheses in the independent baseline. Every red location is UNKNOWN with the native center gate.",font=body,fill="#f4c9c3")
    draw.text((16,428),"Checker = unknown; orange/blue = conditional integer hypotheses. External boundary review is deliberately conservative. Not universal geometry proof.",font=body,fill="#aac7d1")
    canvas.save(out/"ambiguity-detail.png")

def reviewed_boundaries(data,camera):
    # Only the independent controlled author knows the actual separate
    # surfaces. Mark reviewed depth-discontinuity support explicitly;
    # do not derive it from or feed truth disparities to the engine.
    result=data[camera+"_validity"].copy()
    for i,d in enumerate(data["truth_"+camera]):
        edge=np.zeros((H,W),bool)
        e=d[:,:-1]!=d[:,1:];edge[:,:-1]|=e;edge[:,1:]|=e
        e=d[:-1,:]!=d[1:,:];edge[:-1,:]|=e;edge[1:,:]|=e
        result[i][edge,:3]=0.
    return result


def tree_hashes(path):
    return {str(p.relative_to(path)):sha(p) for p in path.rglob("*") if p.is_file()}


def compare(directory,receipt,data,roles,params):
    manifest,actual=raw_outputs(directory);mm,matte=matte_outputs(directory/"band_matte")
    assert receipt["published"] and receipt["manifest_sha256"]==sha(directory/"manifest.json")
    assert receipt["provenance_sha256"]==sha(directory/"provenance.json")
    assert Path(receipt["band_matte"]["directory"])==directory/"band_matte"
    assert receipt["band_matte"]["manifest_sha256"]==sha(directory/"band_matte"/"manifest.json")
    assert manifest["band_matte"]["manifest_sha256"]==receipt["band_matte"]["manifest_sha256"]
    rows=[]
    for i in range(N):
        inputs=[roles[k][i] for k in ["left","right","left_validity","right_validity"]]
        ref,om=direct_oracle(*inputs,params);base,bm=direct_oracle(*inputs,params,center_gate=False)
        a=actual[i];v=a[...,2]==1.;bv=base[...,2]==1.
        err=float(np.abs(a.astype(float)-ref).max())
        assert np.array_equal(a[...,[0,1,2,5]].view("u4"),ref[...,[0,1,2,5]].view("u4")),(i,om)
        assert err<2e-6,(i,err)
        assert np.all(a[~v].view("u4")==0)
        expected_matte=np.stack((a[...,5],a[...,5],a[...,5],a[...,2]),axis=-1)
        assert np.array_equal(matte[i].view("u4"),expected_matte.view("u4"))
        rm=receipt["frame_metrics"][i];rr=receipt["raw_frames"][i]
        assert rm["source_frame"]==FIRST+i and rm["raw_interleaved_f32le_sha256"]==words_sha(a)
        assert rr["interleaved_raw_f32le_sha256"]==words_sha(a)
        assert rm["band_matte_straight_rgba_f32le_sha256"]==words_sha(matte[i])
        for k,img in zip(["left","right","left_validity","right_validity"],inputs):
            assert rm["input_rgba_f32le_sha256"][k]==words_sha(img)
        for k in ["valid_pixels","unknown_pixels","unknown_candidate_support","unknown_texture","unknown_center_texture","unknown_residual","unknown_uniqueness","unknown_reciprocal","right_qualified_pixels","selected_band_pixels"]:
            assert rm[k]==om[k],(i,k,rm[k],om[k])
        for k in ("min_accepted_disparity","max_accepted_disparity"):
            assert rm[k+"_px"]==om[k],(i,k)
        assert abs(rm["valid_fraction"]-om["valid_pixels"]/(W*H))<1e-15
        assert rm["candidate_pixel_work"]==W*H*(params["disparity_max_px"]-params["disparity_min_px"]+5)
        assert abs(rm["max_accepted_mean_rgb_sad"]-om["max_direct_accepted_cost"])<2e-8
        assert 0.<=rm["max_integral_cost_uncertainty"]<1e-6
        if om["valid_pixels"]:
            for native,oracle in [("min_certified_uniqueness_margin","min_direct_accepted_margin"),
                                  ("min_certified_horizontal_texture","min_direct_accepted_texture"),
                                  ("min_certified_center_horizontal_texture","min_direct_accepted_center_texture")]:
                assert 0<=om[oracle]-rm[native]+1e-14<1e-6,(i,native,rm[native],om[oracle])
        wrong=int((v&(a[...,1]!=data["truth_left"][i])).sum())
        occ=int((v&data["physical_occluded_left"][i]).sum())
        baseline_wrong=int((bv&(base[...,1]!=data["truth_left"][i])).sum())
        baseline_occ=int((bv&data["physical_occluded_left"][i]).sum())
        rows.append(dict(frame=FIRST+i,max_raw_error=err,raw_words=int(a.size),
                         exact_raw_words=int((a.view("u4")==ref.view("u4")).sum()),matte_exact_words=int(matte[i].size),
                         false_valid_disparity_pixels=wrong,false_valid_occluded_pixels=occ,
                         baseline_wrong_pixels=baseline_wrong,baseline_occluded_pixels=baseline_occ,
                         baseline_accepted_pixels=bm["valid_pixels"],oracle=om,native=rm))
    assert receipt["aggregate_candidate_pixel_work"]==sum(r["native"]["candidate_pixel_work"] for r in rows)
    assert receipt["decoded_role_pixel_samples"]==W*H*N*6
    return actual,matte,rows


def run(binary,stock,out):
    out.mkdir();data=fixture(stock);keys=["left","right","left_validity","right_validity"]
    roles={k:data[k] for k in keys};manifests={}
    for k,images in roles.items():
        p,decoded,_=author(out/k,images,FIRST)
        assert np.array_equal(np.stack(decoded).view("u4"),images.view("u4"));manifests[k]=p
    request=req(out,manifests)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    negative={}
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,arg):
            dest=Path(arg["dest_dir"]);before=c("get_project");listing={p.name for p in out.iterdir()}
            old=tree_hashes(dest) if dest.exists() else None
            try:c(TOOL,**arg)
            except KimoError as e:
                assert any(n in str(e) for n in (needle if isinstance(needle,tuple) else (needle,))),(label,str(e));negative[label]=str(e)
            else:raise AssertionError("unexpected success "+label)
            assert c("get_project")==before and {p.name for p in out.iterdir()}==listing
            if old is not None:assert tree_hashes(dest)==old
        def modified(label,role,mutate,first=FIRST,frame=-1):
            a=roles[role].copy();mutate(a[frame])
            p,_,_=author(out/(label+"-input"),a,first)
            return dict(request,**{role:source(p)},dest_dir=str(out/("refused-"+label)))
        bad=copy.deepcopy(request);bad["left"]["manifest_sha256"]="0"*64
        reject("manifest_hash","manifest SHA256 mismatch",bad)
        reject("aliased_reviewed_roles","distinct actual canonical source directories",dict(request,right=request["left"]))
        # Physical alias despite distinct canonical root and separately
        # written manifest. Exact reviewed bytes alone are insufficient.
        alias=out/"hardlinked-right-validity";alias.mkdir()
        alias_manifest=alias/"manifest.json"
        alias_manifest.write_bytes(manifests["left_validity"].read_bytes())
        for p in manifests["left_validity"].parent.glob("*.exr"):
            os.link(p,alias/p.name)
            assert os.path.samefile(p,alias/p.name)
        reject("physical_hardlink_role_alias",("distinct physical source files",),dict(request,right_validity=source(alias_manifest)))
        reject("missing_rectification_profile","stereo request",dict(request,rectification_profile="unreviewed"))
        reject("wrong_reviewed_clock","exact synchronized",dict(request,rate_num=25,rate_den=1))
        reject("shifted_frame_identity","exact synchronized",modified("shifted-frame","right",lambda a:None,first=FIRST+1))
        reject("zero_focal","positive common focal",dict(request,common_focal_px=0.))
        reject("zero_baseline","positive common focal",dict(request,baseline_meters=0.))
        reject("zero_disparity","positive integer disparity",dict(request,disparity_min_px=0))
        reject("one_candidate","positive integer disparity",dict(request,disparity_max_px=request["disparity_min_px"]))
        reject("unsupported_patch_radius","radius 1..5",dict(request,window_radius=6))
        reject("zero_center_texture_gate","gates invalid",dict(request,min_center_horizontal_texture=0.))
        reject("unbounded_residual_gate","gates invalid",dict(request,max_mean_abs_error=1.))
        reject("reversed_depth_band","gates invalid",dict(request,band_near_m=4.2))
        reject("required_full_coverage","below reviewed minimum",dict(request,min_valid_fraction=1.))
        reject("actual_nonbinary_validity","opaque canonical binary RGB",modified("nonbinary","left_validity",lambda a:a.__setitem__((25,70,0),.25)))
        reject("actual_partial_validity","opaque canonical binary RGB",modified("partial-validity","right_validity",lambda a:a.__setitem__((25,70,3),.4)))
        reject("actual_visible_partial_alpha","reviewed valid source samples must be opaque",modified("visible-alpha","right",lambda a:a.__setitem__((25,70,3),.5)))
        reject("actual_visible_hdr_unbounded","bounded signed linear RGB",modified("visible-range","left",lambda a:a.__setitem__((25,70,0),65.)))
        shifted=roles["right"].copy()
        shifted[..., :3]=np.roll(shifted[..., :3],1,axis=1)
        # Restore hidden invalid words and bound values before querying.
        shifted[roles["right_validity"][...,0]==0.]=roles["right"][roles["right_validity"][...,0]==0.]
        moved=roles["right_validity"][...,0]==1.
        shifted[...,:3][moved]=np.clip(shifted[...,:3][moved],-64.,64.)
        shifted[...,3]=roles["right"][...,3]
        for i in range(N):
            _,wrong_registration_metrics=direct_oracle(roles["left"][i],shifted[i],roles["left_validity"][i],roles["right_validity"][i])
            assert wrong_registration_metrics["valid_pixels"]==0 and wrong_registration_metrics["unknown_residual"]>0
        p,_,_=author(out/"vertically-shifted-right",shifted,FIRST)
        # Exact same .15 gate as the accepted synchronized stereo proof.
        # Independently measured one-row mismatch must yield no qualified
        # reciprocity, rather than a trivially impossible coverage floor.
        reject("unreviewed_vertical_mismatch","below reviewed minimum",dict(request,right=source(p)))
        c("set_limits",max_samples=100)
        try:reject("decoded_resource_gate","decoded role-pixel budget",request)
        finally:c("set_limits",max_samples=None)
        original=manifests["left"].parent/f"frame_{FIRST:08d}.exr";st=original.stat();old=original.read_bytes()
        changed=roles["left"][0].copy();changed[30,80,0]+=.125
        decoy=out/"same-stat-decoy.exr";sdk_write(decoy,changed,FIRST);new=decoy.read_bytes()
        assert len(new)==len(old)
        try:
            original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
            reject("same_stat_original_pin","reviewed SHA256",request)
        finally:
            original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        done=threading.Event();stop=threading.Event();errors=[]
        def race():
            try:
                end=time.monotonic()+90.
                while not stop.is_set() and time.monotonic()<end:
                    if any((p/f"frame_{FIRST:08d}.exr").exists() for p in out.glob(".kimo-stereo-utility-*")):
                        original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns));done.set();return
                    time.sleep(.002)
            except BaseException as e:errors.append(str(e))
        t=threading.Thread(target=race);t.start()
        try:
            reject("late_consumed_source_pin","reviewed SHA256",dict(request,dest_dir=str(out/"refused-race")))
            assert done.is_set() and not errors,(done.is_set(),errors)
        finally:
            stop.set();t.join();original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        # Child was committed only privately. Attack an actual inner
        # verified child after its atomic rename, before outer publish.
        # Full member-set and provenance SHA must be checked again.
        for mode,needle in [("extra","staged matte contains an unexpected member"),("provenance","staged matte provenance changed")]:
            child_done=threading.Event();child_stop=threading.Event();child_errors=[]
            def child_race():
                try:
                    end=time.monotonic()+90.
                    while not child_stop.is_set() and time.monotonic()<end:
                        for parent in out.glob(".kimo-stereo-utility-*"):
                            child=parent/"band_matte";provenance=child/"provenance.json"
                            if provenance.is_file():
                                if mode=="extra":(child/"unexpected-private-scratch").write_bytes(b"not reviewed")
                                else:
                                    with provenance.open("ab") as f:f.write(b"\n")
                                child_done.set();return
                        time.sleep(.0005)
                except BaseException as e:child_errors.append(str(e))
            thread=threading.Thread(target=child_race);thread.start()
            try:
                reject("private_child_"+mode+"_race",needle,dict(request,dest_dir=str(out/("refused-child-"+mode))))
                assert child_done.is_set() and not child_errors,(child_done.is_set(),child_errors)
            finally:child_stop.set();thread.join()
        # Wait for *new* live-source file descriptors during final
        # original rehash, after both outer documents exist. The pinned
        # handles contribute one descriptor per original, so observing a
        # second handle on the same actual pathname witnesses live scope.
        # Actual same-stat output modification and extra-member creation
        # then TARGET the formerly stale-output publication window.
        final_source_paths={str(p) for m in manifests.values() for p in m.parent.glob("*.exr")}
        proc_fd=Path(f"/proc/{k.p.pid}/fd")
        late_output_witness={}
        for mode,needle in [("raw","staged raw utility bytes changed"),("extra","unexpected staged member"),("matte","staged matte frame changed")]:
            done=threading.Event();stop=threading.Event();errors=[]
            def late_output_race():
                try:
                    deadline=time.monotonic()+90.
                    while not stop.is_set() and time.monotonic()<deadline:
                        parents=[p for p in out.glob(".kimo-stereo-utility-*") if (p/"manifest.json").is_file() and (p/"provenance.json").is_file()]
                        if parents:
                            observed=None
                            if proc_fd.is_dir():
                                seen=set()
                                for entry in os.scandir(proc_fd):
                                    try:target=os.readlink(entry.path)
                                    except FileNotFoundError:continue
                                    if target in final_source_paths:
                                        if target in seen:observed=target;break
                                        seen.add(target)
                                if observed is None:
                                    time.sleep(.0002);continue
                            else:
                                observed="final parent documents exist (live descriptor observation unavailable)"
                            parent=parents[0]
                            if mode=="extra":(parent/"unexpected-final-member").write_bytes(b"unreviewed")
                            else:
                                target=(parent if mode=="raw" else parent/"band_matte")/f"frame_{FIRST:08d}.exr"
                                st=target.stat()
                                with target.open("r+b") as f:
                                    f.seek(-1,2);last=f.read(1);f.seek(-1,2);f.write(bytes([last[0]^1]))
                                os.utime(target,ns=(st.st_atime_ns,st.st_mtime_ns))
                            late_output_witness[mode]=observed
                            done.set();return
                        time.sleep(.0002)
                except BaseException as e:errors.append(str(e))
            thread=threading.Thread(target=late_output_race);thread.start()
            try:
                reject("late_output_during_final_source_rehash_"+mode,needle,dict(request,dest_dir=str(out/("late-output-"+mode))))
                assert done.is_set() and not errors,(done.is_set(),errors)
            finally:stop.set();thread.join()
        before=c("get_project");rr=c(TOOL,**request);assert c("get_project")==before
        actual,matte,rows=compare(out/"depth",rr,data,roles,PARAM)
        assert sum(r["baseline_wrong_pixels"] for r in rows)>0
        assert sum(r["false_valid_disparity_pixels"] for r in rows)==0
        assert sum(r["false_valid_occluded_pixels"] for r in rows)==0
        assert sum(r["oracle"]["unknown_center_texture"] for r in rows)>0
        reject("existing_destination","already exists",request)
        # Binary64 depth falls just ABOVE the inclusive far-band bound,
        # while independently rounded stored FLOAT32 Z is exactly 4.
        # MATTE follows unrounded physical hypothesis, NOT rounded Z.
        threshold_params=dict(PARAM,baseline_meters=.0600000001,band_far_m=4.)
        assert threshold_params["common_focal_px"]*threshold_params["baseline_meters"]/D_FG>4.
        assert np.float32(threshold_params["common_focal_px"]*threshold_params["baseline_meters"]/D_FG)==4.
        threshold_request=dict(request,baseline_meters=threshold_params["baseline_meters"],band_far_m=4.,dest_dir=str(out/"depth-rounding-boundary"))
        th=c(TOOL,**threshold_request)
        threshold,threshold_matte,threshold_rows=compare(out/"depth-rounding-boundary",th,data,roles,threshold_params)
        selected=(threshold[...,2]==1)&(threshold[...,1]==D_FG)
        assert selected.any() and np.all(threshold[...,0][selected]==4.) and np.all(threshold[...,5][selected]==0.)
        assert np.all(threshold_matte[...,0][selected]==0.) and np.all(threshold_matte[...,3][selected]==1.)
        assert int(selected.sum())==sum(r["oracle"]["selected_band_pixels"] for r in rows)
        assert np.array_equal(threshold[...,1:3].view("u4"),actual[...,1:3].view("u4"))
        # Native ordinary named-data extraction on actual raw Z/VALID;
        # no display transform, scene gamut or complete-depth claim.
        routed=out/"routed-metric-depth.exr"
        c("extract_exr_channels",source_path=str(out/"depth"/f"frame_{FIRST:08d}.exr"),path=str(routed),
          part_index=0,channels=dict(r="Z",g="Z",b="Z",a="VALID"),domain="data",alpha_mode="straight")
        rimg,rh=sdk_read(routed)
        expected=np.stack([actual[0,...,0]]*3+[actual[0,...,2]],axis=-1)
        assert np.array_equal(rimg.view("u4"),expected.view("u4"))
        assert "chromaticities" not in rh
        # An externally reviewed depth-boundary support exclusion only.
        strict_roles=dict(roles);strict_req=dict(request,dest_dir=str(out/"boundary-reviewed"))
        for camera in ("left","right"):
            role=camera+"_validity";a=reviewed_boundaries(data,camera);strict_roles[role]=a
            p,_,_=author(out/("boundary-reviewed-"+role),a,FIRST);strict_req[role]=source(p)
        ss=c(TOOL,**strict_req);strict_actual,_,strict_rows=compare(out/"boundary-reviewed",ss,data,strict_roles,PARAM)
        assert sum(r["false_valid_disparity_pixels"]+r["false_valid_occluded_pixels"] for r in strict_rows)==0
        assert sum(r["baseline_wrong_pixels"] for r in strict_rows)==0
        assert sum(r["oracle"]["valid_pixels"] for r in strict_rows)<sum(r["oracle"]["valid_pixels"] for r in rows)
        assert sum(r["oracle"]["valid_pixels"] for r in strict_rows)>0
        # Empty valid support must not invent depth, opaque black, or
        # mark zero metric depth as physical; it is legal only if reviewed
        # minimum accepted fraction explicitly allows zero.
        empty_roles=dict(roles);empty_req=dict(request,dest_dir=str(out/"all-unknown"),min_valid_fraction=0.)
        for camera in ("left","right"):
            role=camera+"_validity";a=roles[role].copy();a[...,:3]=0.;empty_roles[role]=a
            p,_,_=author(out/("all-unknown-"+role),a,FIRST);empty_req[role]=source(p)
        # Independently authored all-zero validity files have identical
        # actual bytes yet different physical native source identities.
        assert sha(Path(empty_req["left_validity"]["directory"])/"manifest.json")==sha(Path(empty_req["right_validity"]["directory"])/"manifest.json")
        assert not os.path.samefile(Path(empty_req["left_validity"]["directory"])/f"frame_{FIRST:08d}.exr",Path(empty_req["right_validity"]["directory"])/f"frame_{FIRST:08d}.exr")
        ee=c(TOOL,**empty_req);er,em,empty_rows=compare(out/"all-unknown",ee,data,empty_roles,dict(PARAM,min_valid_fraction=0.))
        assert np.all(er.view("u4")==0) and np.all(em.view("u4")==0)
        # Raw numerical utility cannot masquerade as ordinary picture
        # sequence; the separate known-band matte is normal verified RGBA.
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1])
        c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"];before=c("get_project")
        try:c("ingest_verified_exr_sequence",directory=str(out/"depth"),manifest_sha256=rr["manifest_sha256"],track_id=track,record_start_frame=0)
        except KimoError as e:negative["raw_is_not_picture_manifest"]=str(e)
        else:raise AssertionError("raw numerical utility accepted as picture")
        assert c("get_project")==before
        ing=c("ingest_verified_exr_sequence",directory=rr["band_matte"]["directory"],manifest_sha256=rr["band_matte"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==N and c("verify_original_media")["verified"]==N
        for i,row in enumerate(ing["frames"]):assert row["decoded_straight_rgba_f32le_sha256"]==words_sha(matte[i])
        def replay(name):
            path=out/name
            r=c("export_scene_linear_exr_sequence",dest_dir=str(path),start_frame=0,frame_count=N,alpha_mode="associated")
            assert r["manifest_sha256"]==sha(path/"manifest.json") and r["transparent_canvas"]
            m=json.loads((path/"manifest.json").read_text());arr=[]
            for row in m["frames"]:
                p=path/row["file"];assert sha(p)==row["sha256"]
                a,_=sdk_read(p);arr.append(a)
            return np.stack(arr)
        actual_replay=replay("timeline-replay");warm=replay("timeline-warm-replay")
        assert np.array_equal(actual_replay.view("u4"),matte.view("u4"))
        assert np.array_equal(warm.view("u4"),matte.view("u4"))
    stats=dict(raw_words=sum(r["raw_words"] for r in rows),exact_raw_words=sum(r["exact_raw_words"] for r in rows),
               max_raw_error=max(r["max_raw_error"] for r in rows),exact_matte_words=int(matte.size),
               accepted_pixels=sum(r["oracle"]["valid_pixels"] for r in rows),unknown_pixels=sum(r["oracle"]["unknown_pixels"] for r in rows),
               unknown_center_texture_pixels=sum(r["oracle"]["unknown_center_texture"] for r in rows),
               false_valid_disparity_pixels=sum(r["false_valid_disparity_pixels"] for r in rows),
               false_valid_occluded_pixels=sum(r["false_valid_occluded_pixels"] for r in rows),
               baseline_accepted_pixels=sum(r["baseline_accepted_pixels"] for r in rows),baseline_wrong_pixels=sum(r["baseline_wrong_pixels"] for r in rows),
               baseline_occluded_pixels=sum(r["baseline_occluded_pixels"] for r in rows),
               boundary_reviewed_accepted_pixels=sum(r["oracle"]["valid_pixels"] for r in strict_rows),
               boundary_reviewed_false_valid_pixels=sum(r["false_valid_disparity_pixels"] for r in strict_rows),
               band_pixels=sum(r["oracle"]["selected_band_pixels"] for r in rows),
               fully_unknown_words=int(er.size+em.size),negative_requests=len(negative),rounding_boundary_witness_pixels=int(selected.sum()),late_output_race_witnesses=len(late_output_witness),verified_matte_ingest_frames=N,
               timeline_exact_associated_words=int(actual_replay.size),warm_replay_exact_words=int(warm.size),routed_metric_depth_exact_words=int(rimg.size))
    panel(out,data,actual,matte,stats)
    ambiguity_panel(out,data,actual,strict_actual)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,
               scope="Controlled CC0 stock camera derivatives with physically authored integer disparities, actual per-view visibility and independent reviewed exclusions. Accepted discrete patch evidence is not universal scene geometry validation.",
               request_params=PARAM,stats=stats,rows=rows,boundary_reviewed_rows=strict_rows,all_unknown_rows=empty_rows,
               native_receipt=rr,boundary_reviewed_receipt=ss,all_unknown_receipt=ee,rounding_boundary_receipt=th,rounding_boundary_rows=threshold_rows,late_output_race_witness=late_output_witness,negative=negative,files_sha256=tree_hashes(out))
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(stats,indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

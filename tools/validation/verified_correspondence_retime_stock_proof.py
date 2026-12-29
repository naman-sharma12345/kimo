#!/usr/bin/env python3
"""Actual controlled-stock correspondence retime native proof.

Independent destination-first triangle/pixel clipping followed by inverse
source-cell halfplanes and symmetric degree-two quadrature of the actual
decoded endpoint reconstructions. A known continuously deformed stock
control provides separate withheld intermediate pictures. No inferred
optical flow or claim of reconstructing photographed unobserved motion.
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
from verified_mesh_warp_stock_proof import PROVENANCE,sha,sdk_read,preview,rect,box,clip_linear,triangle_ids,area,BARY
from tracked_plate_insert_sequence_stock_proof import CHROMA

TOOL="retime_verified_correspondence_plate_sequence"
W,H,N,FIRST=160,96,3,1801
COLS,ROWS=5,4
RATE=(30000,1001);OUT_RATE=(60000,1001)
# Strict, explicitly bounded agreement of actual transported associated
# endpoint pictures. The controlled plate is smooth and sampled at true
# authored deformations; unknown disocclusions are not synthesized.
GATES=dict(max_associated_rgb_abs_error=.025,max_associated_rgb_relative_error=.035,max_alpha_abs_error=.015)


def rgba(rgb,a):
    return np.dstack((rgb,np.broadcast_to(a,rgb.shape[:-1]))).astype(np.float32)


def premul(v):
    a=v.astype(float).copy();a[...,:3]*=a[...,3,None];return a


def straight(v):
    out=v.copy();out[...,:3]=np.divide(v[...,:3],v[...,3,None],out=np.zeros_like(v[...,:3]),where=v[...,3,None]>0.)
    return out.astype(np.float32)


def gaussian_rgb(a,sigma):
    # Independent symmetric separable positive lowpass on real source.
    r=int(np.ceil(sigma*4));t=np.arange(-r,r+1);k=np.exp(-.5*(t/sigma)**2);k/=k.sum()
    p=np.pad(a,((0,0),(r,r),(0,0)),mode="edge")
    q=sum(k[i]*p[:,i:i+a.shape[1]] for i in range(len(k)))
    p=np.pad(q,((r,r),(0,0),(0,0)),mode="edge")
    return sum(k[i]*p[i:i+a.shape[0]] for i in range(len(k)))


def regular():
    x,y=np.meshgrid(np.linspace(0,W,COLS),np.linspace(0,H,ROWS))
    return np.stack((x,y),axis=-1).reshape(-1,2)


def authored_grids():
    a=regular();b=a.copy();c=a.copy()
    for i,(dx,dy) in zip([6,7,8,11,12,13],[(11,-3),(13,4),(8,-2),(10,4),(13,-4),(8,2)]):
        b[i]+=[dx,dy]
    for i,(dx,dy) in zip([6,7,8,11,12,13],[(-9,2),(-12,-3),(-8,2),(-10,-4),(-12,3),(-8,-2)]):
        c[i]+=[dx,dy]
    return np.stack([a,b,c])


def sample_assoc(assoc,s):
    u=np.clip(s-.5,[0,0],[W-1,H-1]);xy=u.astype(int);next_xy=np.minimum(xy+1,[W-1,H-1])
    fx,fy=(u-xy).T;x,y=xy.T;xx,yy=next_xy.T
    return assoc[y,x]*((1-fx)*(1-fy))[:,None]+assoc[y,xx]*(fx*(1-fy))[:,None]+assoc[yy,xx]*(fx*fy)[:,None]+assoc[yy,x]*((1-fx)*fy)[:,None]


def point_author(texture,destination):
    # Actual independently constructed source anchor sample centers,
    # using inverse mappings from source lattice into known reference.
    src=regular();assoc=premul(texture)
    yy,xx=np.mgrid[:H,:W];q=np.column_stack(((xx+.5).ravel(),(yy+.5).ravel()))
    out=np.zeros((W*H,4));found=np.zeros(W*H,dtype=bool)
    for ids in triangle_ids(COLS,ROWS):
        dest=destination[ids];mat=np.linalg.solve(np.c_[dest,np.ones(3)],src[ids])
        bary=np.linalg.solve(np.c_[dest,np.ones(3)],np.eye(3))
        xyz=np.column_stack((q,np.ones(len(q))))
        valid=(xyz@bary>=-1e-10).all(axis=1)&~found
        s=xyz[valid]@mat
        out[valid]=sample_assoc(assoc,s);found[valid]=True
    assert found.all()
    return straight(out.reshape(H,W,4))


def fixture(stock):
    stock_helper.W=W;stock_helper.H=H
    photo=stock_helper.stock_frame(stock,"speedboat.webm",1.23).astype(float)
    photo=gaussian_rgb(photo,1.6)*1.18
    yy,xx=np.mgrid[:H,:W];x=xx+.5;y=yy+.5
    # Smooth intense line landmarks anchored in actual stock texture,
    # translated by the known mesh. Broad Gaussian avoids unsupported
    # high-frequency differences between separately sampled endpoints.
    for cx in (66.,108.):
        line=1.55*np.exp(-.5*((x-cx)/3.8)**2)*np.exp(-.5*((y-H/2)/22.)**8)
        photo[...,0]+=line;photo[...,2]+=.24*line
    photo[...,1]-=.32*np.exp(-.5*((x-83.)/8.)**2-.5*((y-65.)/7.)**2)
    dist=np.sqrt(((x-30.)/1.05)**2+((y-70.)/0.9)**2)
    alpha=np.clip((dist-5.)/14.,0.,1.)
    texture=rgba(photo,alpha)
    texture[alpha==0.,:3]=[-0.,-74.,133.]
    grids=authored_grids()
    sources=np.stack([texture,point_author(texture,grids[1]),point_author(texture,grids[2])])
    # Each independently known transparent source anchor can retain
    # different hidden straight RGB. Native retime must never reveal
    # these in interpolated imagery, but original anchors stay exact.
    for i in range(N):sources[i,sources[i,...,3]==0.,:3]=[-0.,-74.-i,133.+i]
    validity=np.ones_like(sources)
    return texture,grids,sources,validity


def area_transport(texture,source,destination):
    # Independent destination-first clipping. Direct target pixel (not
    # native source patch) is cut by inverse source knot halfplanes,
    # then the actual bilinear associated picture is integrated with
    # the positive degree-two symmetric triangle rule.
    assoc=premul(texture);X=np.r_[0.,np.arange(W)+.5,W];Y=np.r_[0.,np.arange(H)+.5,H]
    out=np.zeros((H*W,4));cov=np.zeros((H,W))
    for ids in triangle_ids(COLS,ROWS):
        dest=destination[ids];inverse=np.linalg.solve(np.c_[dest,np.ones(3)],source[ids])
        shape=list(map(tuple,dest));xl,yl,xh,yh=box(shape,W,H)
        tris=[];pixel=[]
        for y in range(yl,yh):
            for x in range(xl,xh):
                piece=rect(shape,x,y);a=area(piece)
                if a==0:continue
                cov[y,x]+=a
                s=np.asarray(piece)@inverse[:2]+inverse[2]
                i0,i1=np.clip(np.floor([s[:,0].min()+.5,s[:,0].max()+.5]).astype(int),0,W)
                j0,j1=np.clip(np.floor([s[:,1].min()+.5,s[:,1].max()+.5]).astype(int),0,H)
                for j in range(j0,j1+1):
                    lo,hi=Y[j:j+2];g=inverse[:,1].copy();g[2]-=lo;gg=-inverse[:,1].copy();gg[2]+=hi
                    p=clip_linear(clip_linear(piece,g),gg)
                    if not p:continue
                    for i in range(i0,i1+1):
                        lo,hi=X[i:i+2];g=inverse[:,0].copy();g[2]-=lo;gg=-inverse[:,0].copy();gg[2]+=hi
                        pp=clip_linear(clip_linear(p,g),gg)
                        for k in range(1,len(pp)-1):
                            tri=[pp[0],pp[k],pp[k+1]]
                            if area(tri)>0:tris.append(tri);pixel.append(y*W+x)
        if not tris:continue
        v=np.asarray(tris);uv=(BARY@v).reshape(-1,2)@inverse[:2]+inverse[2]
        color=sample_assoc(assoc,uv)
        d,e=v[:,1]-v[:,0],v[:,2]-v[:,0];ar=np.abs(d[:,0]*e[:,1]-d[:,1]*e[:,0])*.5
        vals=color.reshape(-1,3,4).mean(axis=1)*ar[:,None]
        np.add.at(out,pixel,vals)
    # Actual full fixed outer raster coverage independently known as 1.
    closure=float(np.max(np.abs(cov-1.)));assert closure<2e-10,closure
    result=out.reshape(H,W,4)/cov[...,None]
    assert np.min(result[...,3])>=-1e-12 and np.max(result[...,3])<=1.+1e-12
    return result,closure


def identity_area(a):
    v=premul(a);x=np.pad(v,((0,0),(1,1),(0,0)),mode="edge")
    u=.125*x[:,:W]+.75*x[:,1:W+1]+.125*x[:,2:W+2]
    y=np.pad(u,((1,1),(0,0),(0,0)),mode="edge")
    return .125*y[:H]+.75*y[1:H+1]+.125*y[2:H+2]


def interval_reference(texture,grids,sources,i):
    mid=(grids[i]+grids[i+1])*.5
    a,ca=area_transport(sources[i],grids[i],mid);b,cb=area_transport(sources[i+1],grids[i+1],mid)
    withheld,cc=area_transport(texture,regular(),mid)
    # Independent exact equivalent area reconstruction for incorrect
    # fixed-coordinate blend (separable integrated tent weights).
    naive=(identity_area(sources[i])+identity_area(sources[i+1]))*.5
    ref=straight((a+b)*.5);known=straight(withheld);bad=straight(naive)
    residual=np.abs(a[...,:3]-b[...,:3]);alpha_res=float(np.abs(a[...,3]-b[...,3]).max())
    ratios=residual/(GATES["max_associated_rgb_abs_error"]+GATES["max_associated_rgb_relative_error"]*np.maximum(np.abs(a[...,:3]),np.abs(b[...,:3])))
    before=float(np.sqrt(np.mean((naive-withheld)**2)));after=float(np.sqrt(np.mean((premul(ref)-withheld)**2)))
    return ref,known,bad,dict(max_independent_transport_rgb_disagreement=float(residual.max()),
        max_independent_transport_alpha_disagreement=alpha_res,max_independent_gate_fraction=float(ratios.max()),
        max_independent_coverage_error=max(ca,cb,cc),naive_known_associated_rms=before,transported_known_associated_rms=after)


def det_reference(a,b):
    from fractions import Fraction as F
    def cross(u,v):return u[0]*v[1]-u[1]*v[0]
    def sub(u,v):return (u[0]-v[0],u[1]-v[1])
    low=None;mid_low=None;witness=None
    for ids in triangle_ids(COLS,ROWS):
        p=[tuple(map(F,q)) for q in a[ids]];q=[tuple(map(F,r)) for r in b[ids]]
        e=sub(p[1],p[0]);f=sub(p[2],p[0]);ee=sub(sub(q[1],q[0]),e);ff=sub(sub(q[2],q[0]),f)
        c0=cross(e,f);c1=cross(e,ff)+cross(ee,f);c2=cross(ee,ff)
        values=[(F(0),c0),(F(1),c0+c1+c2)]
        if c2>0:
            t=-c1/(2*c2)
            if 0<t<1:values.append((t,c0+c1*t+c2*t*t))
        t,d=min(values,key=lambda q:q[1]);m=c0+c1/2+c2/4
        if low is None or d<low:low=d;witness=(ids,t)
        mid_low=m if mid_low is None else min(m,mid_low)
    return low,mid_low,witness


def landmark_error(native,known):
    x=np.arange(W)+.5
    a=premul(native)[...,0];b=premul(known)[...,0];errors=[]
    for left,right in [(43,88),(91,137)]:
        take=(x>=left)&(x<right)
        for y in range(34,62):
            p=np.maximum(a[y,take]-.65,0.);q=np.maximum(b[y,take]-.65,0.)
            if p.sum()>.2 and q.sum()>.2:
                errors.append(float((p*x[take]).sum()/p.sum()-(q*x[take]).sum()/q.sum()))
    assert len(errors)>=48
    return float(np.sqrt(np.mean(np.square(errors))))


def sdk_write_clock(path,texture,frame,rate):
    attrs={"type":OpenEXR.scanlineimage,"compression":OpenEXR.NO_COMPRESSION,"chromaticities":CHROMA,
           "whiteLuminance":100.,"colorInteropID":"lin_rec709_scene","kimoAlphaMode":"straight",
           "kimoPlateFrame":int(frame),"kimoPlateRateNum":rate[0],"kimoPlateRateDen":rate[1]}
    with OpenEXR.File(attrs,{k:np.ascontiguousarray(texture[...,i]) for i,k in enumerate("RGBA")}) as f:f.write(str(path))


def author_clock(folder,images,rate=RATE,first=FIRST):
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


def source(m):
    return dict(directory=str(m.parent),manifest_sha256=sha(m))


def request(out,src,valid,grids):
    return dict(source=source(src),validity=source(valid),dest_dir=str(out/"retimed"),rate_num=RATE[0],rate_den=RATE[1],
                output_rate_num=OUT_RATE[0],output_rate_den=OUT_RATE[1],columns=COLS,rows=ROWS,
                frames=[dict(source_frame=FIRST+i,vertices=g.tolist()) for i,g in enumerate(grids)],**GATES)


def words_sha(x):
    return hashlib.sha256(np.asarray(x,"<f4").tobytes()).hexdigest()


def sdk_outputs(directory):
    doc=json.loads((directory/"manifest.json").read_text());out=[]
    assert doc["alpha"]=="straight" and doc["storage"]=="float32" and doc["gamut"]==0 and doc["reference_white_nits"]==100.
    assert doc["rate"]=={"num":OUT_RATE[0],"den":OUT_RATE[1]} and doc["first_frame"]==2*FIRST
    assert [r["frame"] for r in doc["frames"]]==list(range(2*FIRST,2*(FIRST+N-1)+1))
    for r in doc["frames"]:
        p=directory/r["file"];assert p.stat().st_size==r["bytes"] and sha(p)==r["sha256"]
        a,h=sdk_read(p);assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==r["frame"]
        assert (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==OUT_RATE
        out.append(a)
    return doc,np.stack(out)


def panel(out,sources,actual,known,naive,stats):
    canvas=Image.new("RGB",(1200,690),"#111b25");d=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    d.text((16,8),"KIMO / Verified authored-correspondence 2x plate retime",font=title,fill="#eef5fa")
    d.text((16,44),"Actual CC0 stock and authored moving HDR landmarks. Independent held-out known midpoint, no inferred optical flow.",font=body,fill="#b5cddd")
    for i in range(N-1):
        y=94+i*255
        parts=[("Original source anchor",sources[i]),("Fixed-coordinate blend (ghosting)",naive[i]),
               ("Actual native motion midpoint",actual[2*i+1]),("Withheld known midpoint",known[i])]
        for j,(label,pic) in enumerate(parts):
            x=16+j*295;d.text((x,y-21),label,font=body,fill="#e8eff5")
            canvas.paste(preview(pic).resize((282,169),Image.Resampling.NEAREST),(x,y))
        d.text((16,y+184),f"Source {FIRST+i} to {FIRST+i+1} | output midpoint {2*(FIRST+i)+1} | RMS fixed blend {stats['naive_rms_by_interval'][i]:.4g} to native {stats['native_rms_by_interval'][i]:.4g}.",font=body,fill="#b9d8df")
    d.text((16,640),f"Exact original anchors: {stats['original_anchor_exact_words']:,} words. Independent native midpoint error <= {stats['max_midpoint_oracle_error']:.3g}.",font=body,fill="#c6e7db")
    d.text((16,665),"Display checker only; controlled known motion and transparent evidence, not a photographed high-speed capture.",font=body,fill="#a9c4d0")
    canvas.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();texture,grids,src,valid=fixture(stock)
    sm,src=author_clock(out/"source",src);vm,valid=author_clock(out/"validity",valid)
    req=request(out,sm,vm,grids)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    negative={};rows=[];known=[];naive=[]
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
        def replace(label,role,modify):
            a=(src if role=="source" else valid).copy();modify(a[-1])
            path,_=author_clock(out/(label+"-input"),a)
            return dict(req,**{role:source(path),"dest_dir":str(out/("refused-"+label))})
        bad=copy.deepcopy(req);bad["source"]["manifest_sha256"]="0"*64
        reject("manifest_hash","manifest SHA256 mismatch",bad)
        reject("alias_independent_validity","distinct actual canonical source packages",dict(req,validity=req["source"]))
        reject("non_doubled_clock","exact rational doubled output clock",dict(req,output_rate_num=48000))
        reject("wrong_source_clock","registered source/validity raster, rational clock",dict(req,rate_num=25,rate_den=1,output_rate_num=50,output_rate_den=1))
        reject("missing_original_frame","frame identities/count",dict(req,frames=req["frames"][:2]))
        bad=copy.deepcopy(req);bad["frames"][-1]["source_frame"]=FIRST
        reject("repeated_original_identity","exact ordered original source frame identity",bad)
        reject("unsupported_rgb_gate","strict bounded finite",dict(req,max_associated_rgb_abs_error=.1))
        bad=copy.deepcopy(req);bad["frames"][1]["vertices"][1][1]=.125
        reject("moving_outer_perimeter","fixed exact regular outer perimeter",bad)
        bad=copy.deepcopy(req);bad["frames"][1]["vertices"][7]=bad["frames"][1]["vertices"][6].copy()
        reject("coincident_mesh_vertices","different indexed vertices touch or coincide",bad)
        # Independent exact negative determinant occurs BETWEEN valid endpoint
        # and midpoint checks: a topology which sample-only testing misses.
        a=regular();b=regular();ii=[6,7,8,11,12,13]
        a[ii]=[[16.,31.],[62.,24.],[131.,13.],[59.,58.],[54.,43.],[103.,40.]]
        b[ii]=[[64.,29.],[106.,42.],[141.,43.],[63.,39.],[67.,50.],[109.,60.]]
        fold_actual_min,fold_mid_min,fold_witness=det_reference(a,b)
        fold_open_min=det_reference(a,a)[0];fold_close_min=det_reference(b,b)[0]
        assert fold_open_min>0 and fold_close_min>0 and fold_mid_min>0 and fold_actual_min<0
        folded=copy.deepcopy(req);folded["frames"][0]["vertices"]=a.tolist();folded["frames"][1]["vertices"]=b.tolist()
        reject("continuous_fold_between_valid_samples","continuous determinant",folded)
        y,x=43,70
        reject("missing_actual_source_support","full actual reviewed source validity",
               replace("missing-support","validity",lambda a:a.__setitem__((y,x,slice(0,3)),0.)))
        reject("noncanonical_validity","full actual reviewed source validity",
               replace("invalid-mask","validity",lambda a:a.__setitem__((y,x,0),.5)))
        def rgb_bad(a):a[y-2:y+3,x-2:x+3,0]+=1.2
        reject("real_transported_rgb_disagreement","associated RGB disagreement",replace("rgb-disagree","source",rgb_bad))
        reject("real_transported_alpha_disagreement","alpha disagreement",
               replace("alpha-disagree","source",lambda a:a.__setitem__((slice(y-2,y+3),slice(x-2,x+3),3),.3)))
        reject("nonphysical_input_alpha","alpha",replace("bad-alpha","source",lambda a:a.__setitem__((y,x,3),1.5)))
        # Source exact clock versus separately asserted validity clock.
        foreign=out/"foreign-validity";foreign.mkdir()
        for pp in vm.parent.glob("*.exr"):(foreign/pp.name).write_bytes(pp.read_bytes())
        doc=json.loads(vm.read_text());doc["rate"]={"num":25,"den":1};fm=foreign/"manifest.json";fm.write_text(json.dumps(doc)+"\n")
        reject("validity_clock_mismatch","registered source/validity raster, rational clock",dict(req,validity=source(fm)))
        # Existing exact-rate profile supports 25→50, 30→60 and
        # 30000/1001→60000/1001; unsupported 24→48 must not be mislabeled.
        sr24,_=author_clock(out/"source24",src[:2],rate=(24,1))
        v24,_=author_clock(out/"validity24",valid[:2],rate=(24,1))
        reject("unsupported_canonical_double_clock","unsupported exact doubled output clock",
               dict(req,source=source(sr24),validity=source(v24),frames=req["frames"][:2],rate_num=24,rate_den=1,output_rate_num=48,output_rate_den=1))
        c("set_limits",max_samples=100)
        try:reject("decoded_resource_budget","role-pixel work budget",req)
        finally:c("set_limits",max_samples=None)
        original=sm.parent/f"frame_{FIRST:08d}.exr";st=original.stat();old=original.read_bytes()
        altered=src[0].copy();altered[y,x,0]+=.125;decoy=out/"same-stat-decoy.exr"
        sdk_write_clock(decoy,altered,FIRST,RATE);new=decoy.read_bytes();assert len(new)==len(old)
        try:
            original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
            reject("same_stat_source_pin","reviewed SHA256",req)
        finally:
            original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        # Actual late source identity race after the exact source anchor
        # has already been staged. It must fail final original verification.
        race_done=threading.Event();stop=threading.Event();race_errors=[]
        def race():
            try:
                end=time.monotonic()+90.
                while not stop.is_set() and time.monotonic()<end:
                    if any((p/f"frame_{2*FIRST:08d}.exr").exists() for p in out.glob(".kimo-verified-sequence-*")):
                        original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns));race_done.set();return
                    time.sleep(.005)
            except BaseException as e:race_errors.append(str(e))
        t=threading.Thread(target=race);t.start()
        try:
            reject("late_staged_anchor_source_race","reviewed SHA256",dict(req,dest_dir=str(out/"refused-race")))
            assert race_done.is_set() and not race_errors,(race_done.is_set(),race_errors)
        finally:
            stop.set();t.join();original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        baseline=c("get_project");rr=c(TOOL,**req);assert rr["published"] and c("get_project")==baseline
        assert rr["source_rate"]=={"num":RATE[0],"den":RATE[1]} and rr["output_rate"]=={"num":OUT_RATE[0],"den":OUT_RATE[1]}
        assert rr["original_frames"]==N and rr["output_frames"]==2*N-1
        _,actual=sdk_outputs(out/"retimed")
        assert rr["receipt"]["manifest_sha256"]==sha(out/"retimed"/"manifest.json")
        for i,img in enumerate(actual[::2]):
            assert np.array_equal(img.view("u4"),src[i].view("u4"))
            row=rr["frame_metrics"][2*i];assert row["kind"]=="original_anchor"
            assert row["source_frame"]==FIRST+i and row["output_frame"]==2*(FIRST+i)
            assert row["source_rgba_f32le_sha256"]==row["output_rgba_f32le_sha256"]==words_sha(src[i])
            assert row["source_validity_rgba_f32le_sha256"]==words_sha(valid[i])
        control=out/"withheld-known-midpoint";control.mkdir()
        for i,img in enumerate(actual[1::2]):
            ref,truth,bad,m=interval_reference(texture,grids,src,i);known.append(truth);naive.append(bad)
            row=rr["frame_metrics"][2*i+1];assert row["kind"]=="motion_midpoint" and row["phase"]=={"num":1,"den":2}
            assert row["source_open_frame"]==FIRST+i and row["source_close_frame"]==FIRST+i+1 and row["output_frame"]==2*(FIRST+i)+1
            err=float(np.abs(img.astype(float)-ref).max());assert err<2e-6,(i,err)
            assert np.all(img[img[...,3]==0.,:3].view("u4")==0)
            assert row["zero_alpha_midpoint_pixels"]==int((img[...,3]==0.).sum())
            for tag,idx in [("open",i),("close",i+1)]:
                assert row[tag+"_source_rgba_f32le_sha256"]==words_sha(src[idx])
                assert row[tag+"_validity_rgba_f32le_sha256"]==words_sha(valid[idx])
            assert row["output_rgba_f32le_sha256"]==words_sha(img)
            assert abs(row["max_transported_associated_rgb_disagreement"]-m["max_independent_transport_rgb_disagreement"])<1e-10
            assert abs(row["max_transported_alpha_disagreement"]-m["max_independent_transport_alpha_disagreement"])<1e-10
            assert abs(row["max_rgb_gate_fraction"]-m["max_independent_gate_fraction"])<1e-10
            assert row["max_independent_boundary_seam"]<2e-9 and row["max_independent_full_coverage_error"]<2e-9
            assert abs(row["open_integrated_geometric_area"]-W*H)<1e-8 and abs(row["close_integrated_geometric_area"]-W*H)<1e-8
            true_min,mid_min,_=det_reference(grids[i],grids[i+1])
            assert 0.<row["continuous_min_certified_determinant"]<=float(true_min)+1e-8
            assert abs(row["actual_midpoint_min_determinant"]-float(mid_min))<1e-10
            sdk_write_clock(control/f"frame_{2*(FIRST+i)+1:08d}.exr",truth,2*(FIRST+i)+1,OUT_RATE)
            before=float(np.sqrt(np.mean((premul(bad)-premul(truth))**2)))
            after=float(np.sqrt(np.mean((premul(img)-premul(truth))**2)))
            landmark=landmark_error(img,truth)
            assert after<.002 and after<before*.025 and landmark<.1,(i,before,after,landmark)
            rows.append(dict(output_frame=2*(FIRST+i)+1,words=int(ref.size),exact_oracle_words=int((img.view("u4")==ref.view("u4")).sum()),
                             max_midpoint_oracle_error=err,independent_exact_continuous_min_determinant=str(true_min),
                             independent_exact_midpoint_min_determinant=str(mid_min),native_known_associated_rms=after,
                             naive_known_associated_rms=before,landmark_rms_px=landmark,oracle=m,native=row))
        anchor_words=int(src.size);assert sum(r["native"]["topology_work"]+r["native"]["open_analytic_work"]+r["native"]["close_analytic_work"]+r["native"]["blend_work"] for r in rows)==rr["aggregate_analytic_work"]
        reject("existing_destination","already exists",req)
        c("new_project",width=W,height=H,fps=OUT_RATE[0]/OUT_RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ing=c("ingest_verified_exr_sequence",directory=str(out/"retimed"),manifest_sha256=rr["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==2*N-1 and c("verify_original_media")["verified"]==2*N-1
        for i,row in enumerate(ing["frames"]):
            assert row["source_frame"]==2*FIRST+i and row["record_frame"]==i and row["decoded_straight_rgba_f32le_sha256"]==words_sha(actual[i])
        def replay(name):
            path=out/name
            r=c("export_scene_linear_exr_sequence",dest_dir=str(path),start_frame=0,frame_count=2*N-1,alpha_mode="associated")
            assert r["manifest_sha256"]==sha(path/"manifest.json") and r["transparent_canvas"]
            m=json.loads((path/"manifest.json").read_text());result=[]
            for row in m["frames"]:
                pp=path/row["file"];assert sha(pp)==row["sha256"];p,_=sdk_read(pp);result.append(p)
            return np.stack(result)
        replayed=replay("timeline-replay");warm=replay("timeline-warm-replay")
        expected=premul(actual).astype(np.float32);expected[...,:3][expected[...,3]==0.]=0.
        replay_error=float(np.abs(replayed.astype(float)-expected).max())
        assert replay_error<2e-6 and np.array_equal(replayed.view("u4"),warm.view("u4"))
    stats=dict(original_anchor_exact_words=anchor_words,midpoint_words=sum(r["words"] for r in rows),
               midpoint_exact_oracle_words=sum(r["exact_oracle_words"] for r in rows),max_midpoint_oracle_error=max(r["max_midpoint_oracle_error"] for r in rows),
               minimum_certified_determinant=min(r["native"]["continuous_min_certified_determinant"] for r in rows),
               max_native_seam=max(r["native"]["max_independent_boundary_seam"] for r in rows),
               max_transported_rgb_disagreement=max(r["native"]["max_transported_associated_rgb_disagreement"] for r in rows),
               max_transported_alpha_disagreement=max(r["native"]["max_transported_alpha_disagreement"] for r in rows),
               max_transported_rgb_gate_fraction=max(r["native"]["max_rgb_gate_fraction"] for r in rows),
               zero_alpha_midpoint_pixels=sum(r["native"]["zero_alpha_midpoint_pixels"] for r in rows),
               naive_rms_by_interval=[r["naive_known_associated_rms"] for r in rows],native_rms_by_interval=[r["native_known_associated_rms"] for r in rows],
               max_landmark_rms_px=max(r["landmark_rms_px"] for r in rows),
               native_aggregate_work=rr["aggregate_analytic_work"],negative_requests=len(negative),verified_ingest_frames=2*N-1,
               timeline_replay_max_associated_error=replay_error,warm_replay_exact_words=int(warm.size))
    known=np.stack(known);naive=np.stack(naive)
    panel(out,src,actual,known,naive,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,source_rate=RATE,output_rate=OUT_RATE,
               authored_grids=grids.tolist(),gates=GATES,stats=stats,rows=rows,native_receipt=rr,negative=negative,
               continuous_fold_negative_control=dict(exact_minimum_determinant=str(fold_actual_min),exact_open_minimum=str(fold_open_min),
                   exact_midpoint_minimum=str(fold_mid_min),exact_close_minimum=str(fold_close_min),triangle=fold_witness[0],phase=str(fold_witness[1])),
               files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(stats,indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

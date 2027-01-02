#!/usr/bin/env python3
"""Native coherent two-plane aperture stock proof.

Independent exact rational oracle: clip each relative source-knot
rectangle BY the pupil halfplanes (opposite to the native clip order),
integrate x^m*y^n using directed Green boundary polynomial integrals,
and derive exact rational front/back and joint bilinear coefficients.
Then evaluate the full decoded picture with those independent coefficients.
No photographed multi-depth capture, inferred depth, finite-pixel area
sampling, or guessed content behind the foreground is claimed.
"""
import argparse
import copy
import hashlib
import json
import math
import os
import sys
import threading
import time
from collections import defaultdict
from fractions import Fraction as F
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as stock_helper
from verified_mesh_warp_stock_proof import author,PROVENANCE,RATE,sha,sdk_read,sdk_write,preview

TOOL="defocus_verified_aperture_plate_sequence"
W,H,N,FIRST=160,96,3,1701
PUPIL=[[-1.,-.375],[-.125,-.875],[.875,-.5625],[1.,.375],[0.,.875],[-.875,.5625]]
FOCUS=[(6.,-3.5),(2.5,-6.),(0.,0.)]


def rgba(rgb,a=1.):
    return np.dstack((rgb,np.broadcast_to(a,rgb.shape[:-1]))).astype(np.float32)


def premul(p):
    a=p.astype(float).copy();a[...,:3]*=a[...,3,None];return a


def straight(a):
    out=a.copy();out[...,:3]=np.divide(a[...,:3],a[...,3,None],out=np.zeros_like(a[...,:3]),where=a[...,3,None]>0.)
    return out.astype(np.float32)


def fixture(stock):
    stock_helper.W=W;stock_helper.H=H
    yy,xx=np.mgrid[:H,:W];x=xx+.5;y=yy+.5
    all_roles={k:[] for k in ["foreground","foreground_validity","backing","backing_validity","base","region"]}
    for i in range(N):
        bg=stock_helper.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.82+.38*i).astype(float)*1.12
        fg=stock_helper.stock_frame(stock,"mthood.webm" if i%2==0 else "speedboat.webm",1.02+.25*i).astype(float)*np.array([.55,.43,.36])
        # Actual stock texture on an authored foreground ribbon, fine
        # partial-alpha edge and separate thin filament.
        center=59.+8.*i+4.5*np.sin(y*.105+i)+.09*(y-H/2)
        ribbon=np.clip((7.-np.abs(x-center))/1.7+.5,0.,1.)
        thin=np.clip((1.3-np.abs(x-(94.+3*i-.32*(y-H/2))))/1.4+.5,0.,1.)
        af=1-(1-ribbon)*(1-.77*thin)
        fg+=np.array([.026,.018,.013])
        fg[(x<5)&(y<5)]=[-5.,12.,-.25]
        fg[af==0.]=[123.,-91.,77.] # straight hidden source must not bleed.
        foreground=rgba(fg,af)
        # Isolated authored HDR impulses on real complete backing; a few
        # are deliberately behind/near the moving foreground boundary.
        for j,(cx,cy) in enumerate([(31,22),(48,40),(62,35),(70,47),(89,55),(106,25),(128,36),(103,72),(43,70)]):
            cx+=i*3
            bg[cy,cx]+=np.array([22.,8.,3.]) if j%2==0 else np.array([5.,13.,24.])
        bg[43:47,30:34,1]=-.21
        ab=np.ones((H,W))
        ab[(x>116)&(x<147)&(y>62)&(y<87)]=0.
        ab[(x>18)&(x<38)&(y>56)&(y<77)]=.38
        # Known semi-transparent backing patch crosses the foreground
        # edge, providing an actual correlated-alpha witness as well as
        # colored radiance at the separately authored HDR highlights.
        ab[(x>center+4)&(x<center+11)&(y>26)&(y<64)]=.32
        bg[ab==0.]=[-83.,95.,57.] # actual transparent backing, not missing content.
        backing=rgba(bg,ab)
        pp=premul(foreground);bb=premul(backing)
        base=straight(pp+(1-pp[...,3,None])*bb)
        z=np.clip(np.minimum.reduce([x-9,W-9-x,y-8,H-8-y])/5.,0.,1.)
        # Canonical actual source validity outside selected pupil support;
        # every contributing source of every selected ray must be known.
        vf=np.ones((H,W));vb=np.ones((H,W))
        vf[(x<2)|(y<2)]=0.;vb[(x>W-2)|(y>H-2)]=0.
        hidden=(z==0)&(x<8)&(y<8);base[hidden]=[-0.,-63.,77.,0.]
        partial=(z==0)&(x>W-7)&(y>H-7);base[partial]=[-.5,8.,-.25,.37]
        all_roles["foreground"].append(foreground);all_roles["backing"].append(backing)
        all_roles["foreground_validity"].append(rgba(np.repeat(vf[...,None],3,axis=-1)))
        all_roles["backing_validity"].append(rgba(np.repeat(vb[...,None],3,axis=-1)))
        all_roles["base"].append(base);all_roles["region"].append(rgba(np.repeat(z[...,None],3,axis=-1)))
    return {k:np.stack(v) for k,v in all_roles.items()}


def cross(a,b):
    return a[0]*b[1]-a[1]*b[0]


def minus(a,b):
    return (a[0]-b[0],a[1]-b[1])


def aperture_cell(rect,pupil):
    # Start rectangle, clip against each pupil half-plane in exact
    # rational arithmetic. The native implementation clips the original
    # pupil against coordinate planes, then quadratures triangles.
    v=list(rect)
    for a,b in zip(pupil,pupil[1:]+pupil[:1]):
        if not v:return []
        edge=minus(b,a);out=[]
        p=v[-1];u=cross(edge,minus(p,a))
        for q in v:
            t=cross(edge,minus(q,a))
            if (u>=0)!=(t>=0):
                k=u/(u-t);out.append((p[0]+k*(q[0]-p[0]),p[1]+k*(q[1]-p[1])))
            if t>=0:out.append(q)
            p,u=q,t
        v=out
    return v


def moment(v,m,n):
    # Exact Green integral: int x^m y^n dA = (1/(m+1)) int_boundary
    # x^(m+1) y^n dy. No triangle quadrature or point sampling.
    if len(v)<3:return F(0)
    total=F(0)
    for p,q in zip(v,v[1:]+v[:1]):
        dx=q[0]-p[0];dy=q[1]-p[1]
        if dy==0:continue
        for i in range(m+2):
            a=math.comb(m+1,i)*p[0]**(m+1-i)*dx**i
            for j in range(n+1):
                b=math.comb(n,j)*p[1]**(n-j)*dy**j
                total+=a*b*dy/F((m+1)*(i+j+1))
    return total


def poly_multiply(a,b):
    return (a[0]*b[0],a[0]*b[1]+a[1]*b[0],a[1]*b[1])


def integrate(moment_map,a,b):
    return sum((moment_map[i,j]*x*y for i,x in enumerate(a) for j,y in enumerate(b)),F(0))


def event_grid(lo,hi,scales):
    out={lo,hi}
    for k in scales:
        if k==0:continue
        a,b=sorted([-k*lo,-k*hi])
        for j in range(math.ceil(a),math.floor(b)+1):
            v=-F(j)/k
            if lo<v<hi:out.add(v)
    return sorted(out)


def coefficients(k,mid):
    ix,iy=(math.floor(-k*d) for d in mid)
    u=(-F(ix),-k);v=(-F(iy),-k)
    cu=(1-u[0],-u[1]);cv=(1-v[0],-v[1])
    return [((ix,iy),cu,cv),((ix+1,iy),u,cv),((ix+1,iy+1),u,v),((ix,iy+1),cu,v)]


def exact_weights(f,b,pupil=PUPIL):
    f,b=F(f),F(b);p=[tuple(F(x) for x in q) for q in pupil]
    xs=event_grid(min(q[0] for q in p),max(q[0] for q in p),[f,b])
    ys=event_grid(min(q[1] for q in p),max(q[1] for q in p),[f,b])
    fw=defaultdict(F);bw=defaultdict(F);joint=defaultdict(F);area=moment(p,0,0)
    cells=0;integrated=F(0);mx=F(0);my=F(0)
    for y0,y1 in zip(ys[:-1],ys[1:]):
        for x0,x1 in zip(xs[:-1],xs[1:]):
            poly=aperture_cell([(x0,y0),(x1,y0),(x1,y1),(x0,y1)],p)
            mm={(m,n):moment(poly,m,n) for m in range(3) for n in range(3)}
            if mm[0,0]==0:continue
            assert mm[0,0]>0
            integrated+=mm[0,0];mx+=mm[1,0];my+=mm[0,1];cells+=1
            mid=((x0+x1)/2,(y0+y1)/2)
            front=coefficients(f,mid);back=coefficients(b,mid)
            for off,u,v in front:
                z=integrate(mm,u,v);assert z>=0
                if z:fw[off]+=z
            for off,u,v in back:
                z=integrate(mm,u,v);assert z>=0
                if z:bw[off]+=z
            for of,u,v in front:
                for ob,a,c in back:
                    z=integrate(mm,poly_multiply(u,a),poly_multiply(v,c));assert z>=0
                    if z:joint[of,ob]+=z
    assert integrated==area and mx==moment(p,1,0) and my==moment(p,0,1)
    assert sum(fw.values())==sum(bw.values())==sum(joint.values())==area
    for off,v in fw.items():assert sum(q for (of,ob),q in joint.items() if of==off)==v
    for off,v in bw.items():assert sum(q for (of,ob),q in joint.items() if ob==off)==v
    return ({k:float(v/area) for k,v in fw.items()},{k:float(v/area) for k,v in bw.items()},
            {k:float(v/area) for k,v in joint.items()},
            dict(pupil_area=float(area),partition_cells=(len(xs)-1)*(len(ys)-1),nonempty_partition_cells=cells,
                 foreground_basis_weights=len(fw),backing_basis_weights=len(bw),correlated_joint_weights=len(joint),
                 exact_green_area=str(area),exact_green_centroid_x=str(mx/area),exact_green_centroid_y=str(my/area)))


def oracle(data,i):
    fw,bw,jw,metrics=exact_weights(*FOCUS[i])
    foreground=premul(data["foreground"][i]);backing=premul(data["backing"][i])
    base=data["base"][i];region=data["region"][i,...,0]
    act=region>0.;yy,xx=np.nonzero(act);weight=region[act,None].astype(float)
    f={};b={}
    for off in fw:
        x,y=off;assert np.all((xx+x>=0)&(xx+x<W)&(yy+y>=0)&(yy+y<H))
        assert np.all(data["foreground_validity"][i,yy+y,xx+x,0]==1.)
        f[off]=foreground[yy+y,xx+x]
    for off in bw:
        x,y=off;assert np.all((xx+x>=0)&(xx+x<W)&(yy+y>=0)&(yy+y<H))
        assert np.all(data["backing_validity"][i,yy+y,xx+x,0]==1.)
        b[off]=backing[yy+y,xx+x]
    front_mean=sum((a*f[k] for k,a in fw.items()),np.zeros((len(xx),4)))
    back_mean=sum((a*b[k] for k,a in bw.items()),np.zeros((len(xx),4)))
    # Direct exact Green coefficient oracle of correlated aperture
    # visibility. Independent blur-then-over is calculated only as the
    # intentionally incorrect control, never as native reference.
    joint_back=sum((a*b[bo]*(1-f[fo][:,3,None]) for (fo,bo),a in jw.items()),np.zeros((len(xx),4)))
    joint_comp=front_mean+joint_back
    independent_comp=front_mean+(1-front_mean[:,3,None])*back_mean
    visible_base=premul(base)[act]
    result=base.copy();wrong=base.copy()
    for image,comp in [(result,joint_comp),(wrong,independent_comp)]:
        v=visible_base*(1-weight)+comp*weight
        assert np.all(v[:,3]>=0.) and np.all(v[:,3]<=1.+1e-12)
        image[act]=straight(v)
    difference=np.abs(premul(result)-premul(wrong))
    metrics["max_independent_blur_then_over_error"]=float(difference.max())
    metrics["correlated_vs_independent_alpha_error"]=float(difference[...,3].max())
    metrics["correlated_difference_pixels"]=int(np.count_nonzero(difference.max(axis=-1)>1e-5))
    metrics["zero_alpha_active_pixels"]=int(np.count_nonzero((result[...,3]==0.)&act))
    metrics["active_pixels"]=len(xx)
    return result,wrong,metrics


def source(manifest):
    return dict(directory=str(manifest.parent),manifest_sha256=sha(manifest))


def request(out,manifests):
    return dict(foreground=source(manifests["foreground"]),foreground_validity=source(manifests["foreground_validity"]),
                backing=source(manifests["backing"]),backing_validity=source(manifests["backing_validity"]),
                base=source(manifests["base"]),repair_region=source(manifests["region"]),pupil_vertices=PUPIL,
                frames=[dict(source_frame=FIRST+i,foreground_signed_defocus_px=f,backing_signed_defocus_px=b) for i,(f,b) in enumerate(FOCUS)],
                dest_dir=str(out/"coherent"))


def sdk_outputs(directory):
    m=json.loads((directory/"manifest.json").read_text());arr=[]
    assert m["alpha"]=="straight" and m["storage"]=="float32" and m["rate"]=={"num":RATE[0],"den":RATE[1]} and m["gamut"]==0
    assert [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+N))
    for row in m["frames"]:
        p=directory/row["file"];assert p.stat().st_size==row["bytes"] and sha(p)==row["sha256"]
        img,h=sdk_read(p)
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==row["frame"] and h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1]
        arr.append(img)
    return m,np.stack(arr)


def words_sha(x):
    return hashlib.sha256(np.asarray(x,"<f4").tobytes()).hexdigest()


def panel(out,data,actual,wrong,stats):
    canvas=Image.new("RGB",(1200,690),"#111b25");d=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    d.text((16,9),"KIMO / Coherent continuous-aperture plate defocus",font=title,fill="#eef4fa")
    d.text((16,45),"Real CC0 textures and known authored front/back planes, shaped pupil and HDR highlights. No missing scene detail inferred.",font=body,fill="#aac7d5")
    for i in range(2):
        y=94+i*255
        diff=np.abs(premul(actual[i])-premul(wrong[i])).max(axis=2)
        heat=np.clip(diff/max(float(diff.max()),1e-15),0.,1.)
        rgb=np.stack((np.sqrt(heat),np.clip(2*heat,0,1),np.zeros_like(heat)),axis=-1)
        figures=[("Reference-time point composite",preview(data["base"][i])),
                 ("Incorrect independent blur then over",preview(wrong[i])),
                 ("Actual native coherent pupil",preview(actual[i])),
                 ("Difference (display heatmap)",Image.fromarray((rgb*255).astype(np.uint8)))]
        for j,(label,im) in enumerate(figures):
            x=16+j*295;d.text((x,y-21),label,font=body,fill="#e7eff5")
            canvas.paste(im.resize((282,169),Image.Resampling.NEAREST),(x,y))
        d.text((16,y+185),f"Frame {FIRST+i} | foreground signed defocus {FOCUS[i][0]:g}px; backing {FOCUS[i][1]:g}px. Same-aperture visibility prevents blur-then-over halos.",font=body,fill="#b9d7dc")
    d.text((16,640),f"Native versus exact rational Green oracle max RGBA error {stats['max_green_rgba_error']:.3g}; independent-blur error {stats['max_independent_blur_then_over_error']:.3g}.",font=body,fill="#c3e7d8")
    d.text((16,664),"Checker/color display only; transparent backing and preserved signed/hidden exterior are intentional.",font=body,fill="#adcbd7")
    canvas.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();data=fixture(stock);manifests={}
    for key,images in data.items():
        path,decoded,_=author(out/key,list(images),first=FIRST)
        assert np.array_equal(np.stack(decoded).view("u4"),images.view("u4"))
        manifests[key]=path
    req=request(out,manifests)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    negative={};rows=[];wrongs=[];refs=[]
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,arg):
            dest=Path(arg["dest_dir"]);baseline=c("get_project");listing={p.name for p in out.iterdir()}
            old={p.name:sha(p) for p in dest.iterdir()} if dest.exists() else None
            try:c(TOOL,**arg)
            except KimoError as e:
                assert needle in str(e),(label,str(e));negative[label]=str(e)
            else:raise AssertionError("unexpected success: "+label)
            assert c("get_project")==baseline and {p.name for p in out.iterdir()}==listing
            if old is not None:assert {p.name:sha(p) for p in dest.iterdir()}==old
        def replace(label,role,modify,frame=-1):
            images=data[role].copy();modify(images[frame])
            path,_,_=author(out/(label+"-input"),list(images),first=FIRST)
            return dict(req,**{"repair_region" if role=="region" else role:source(path),"dest_dir":str(out/("refused-"+label))})
        bad=copy.deepcopy(req);bad["foreground"]["manifest_sha256"]="0"*64
        reject("manifest_hash","manifest SHA256 mismatch",bad)
        reject("aliased_depth_roles","different actual canonical directories",dict(req,backing=req["foreground"]))
        reject("missing_frame","frame identities/count",dict(req,frames=req["frames"][:2]))
        bad=copy.deepcopy(req);bad["frames"][-1]["source_frame"]=FIRST
        reject("repeated_frame_identity","ordered source frame identity",bad)
        reject("clockwise_pupil","strictly convex counterclockwise",dict(req,pupil_vertices=PUPIL[::-1]))
        reject("concave_pupil","strictly convex counterclockwise",dict(req,pupil_vertices=[[-1,-1],[1,-1],[0,0],[1,1],[-1,1]]))
        reject("duplicate_pupil_vertex","strictly convex counterclockwise",dict(req,pupil_vertices=[[-1,-1],[1,-1],[1,-1],[1,1],[-1,1]]))
        reject("out_of_bounds_pupil","bounded finite normalized vertices",dict(req,pupil_vertices=[[-2,-1],[1,-1],[1,1],[-1,1]]))
        bad=copy.deepcopy(req);bad["frames"][-1]["foreground_signed_defocus_px"]=25.
        reject("excessive_defocus","bounded finite signed",bad)
        bad=copy.deepcopy(req);bad["frames"][-1]["foreground_signed_defocus_px"]=-2.;bad["frames"][-1]["backing_signed_defocus_px"]=1.
        reject("contradictory_depth_order","front >= back",bad)
        y,x=45,75
        reject("actual_ray_outside_raster","continuous ray exits",replace("ray-outside","region",lambda a:a.__setitem__((0,0,slice(0,3)),1.),0))
        reject("missing_foreground_contributor","missing independently reviewed source support",
               replace("missing-foreground","foreground_validity",lambda a:a.__setitem__((y,x,slice(0,3)),0.)))
        reject("missing_backing_contributor","missing independently reviewed source support",
               replace("missing-back","backing_validity",lambda a:a.__setitem__((y,x,slice(0,3)),0.)))
        reject("nonbinary_validity","canonical binary",replace("bad-validity","backing_validity",lambda a:a.__setitem__((0,0,slice(0,3)),.5)))
        reject("malformed_repair_mask","canonical scalar",replace("bad-region","region",lambda a:a.__setitem__((y,x,1),.123)))
        reject("nonphysical_input_alpha","alpha",replace("bad-alpha","foreground",lambda a:a.__setitem__((y,x,3),1.5)))
        zero=data["region"].copy();zero[...,:3]=0.
        zz,_,_=author(out/"zero-region-input",list(zero),first=FIRST)
        reject("no_active_region","no active reviewed region",dict(req,repair_region=source(zz)))
        pp=out/"clock-mismatch";pp.mkdir()
        for p in manifests["foreground"].parent.glob("*.exr"):
            (pp/p.name).write_bytes(p.read_bytes())
        m=json.loads(manifests["foreground"].read_text());m["rate"]={"num":24,"den":1}
        mp=pp/"manifest.json";mp.write_text(json.dumps(m)+"\n")
        reject("registered_clock_mismatch","exact same registered raster",dict(req,foreground=source(mp)))
        c("set_limits",max_samples=100)
        try:reject("reviewed_resource_budget","role-pixel work budget",req)
        finally:c("set_limits",max_samples=None)
        # Same-size same-mtime physically authored original decoy.
        original=manifests["backing"].parent/f"frame_{FIRST:08}.exr"
        stamp=original.stat();old=original.read_bytes();modified=data["backing"][0].copy();modified[y,x,0]+=.125
        decoy=out/"same-stat-decoy.exr";sdk_write(decoy,modified,FIRST);new=decoy.read_bytes();assert len(new)==len(old)
        try:
            original.write_bytes(new);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
            reject("same_stat_source_pin","reviewed SHA256",req)
        finally:
            original.write_bytes(old);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        # Actual post-snapshot source change after first staged output.
        # Alter already consumed backing, not an unconsumed source frame.
        race_done=threading.Event();stop=threading.Event();race_errors=[]
        def race():
            try:
                end=time.monotonic()+90.
                while not stop.is_set() and time.monotonic()<end:
                    if any((p/f"frame_{FIRST:08}.exr").exists() for p in out.glob(".kimo-verified-sequence-*")):
                        original.write_bytes(new);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns));race_done.set();return
                    time.sleep(.005)
            except BaseException as e:race_errors.append(str(e))
        t=threading.Thread(target=race);t.start()
        try:
            reject("late_post_snapshot_source_race","reviewed SHA256",dict(req,dest_dir=str(out/"refused-race")))
            assert race_done.is_set() and not race_errors,(race_done.is_set(),race_errors)
        finally:
            stop.set();t.join();original.write_bytes(old);os.utime(original,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        before=c("get_project");rr=c(TOOL,**req);assert rr["published"] and c("get_project")==before
        _,actual=sdk_outputs(out/"coherent")
        assert rr["receipt"]["manifest_sha256"]==sha(out/"coherent"/"manifest.json")
        for i,img in enumerate(actual):
            ref,wrong,met=oracle(data,i);refs.append(ref);wrongs.append(wrong)
            row=rr["frame_metrics"][i];assert row["source_frame"]==FIRST+i
            diff=np.abs(img.astype(float)-ref)
            err=float(diff.max());assert err<2e-6,(i,err)
            active=data["region"][i,...,0]>0.
            assert np.array_equal(img[~active].view("u4"),data["base"][i,~active].view("u4"))
            assert row["active_pixels"]==met["active_pixels"] and row["protected_exact_pixels"]==int((~active).sum())
            assert row["zero_alpha_active_pixels"]==met["zero_alpha_active_pixels"]
            assert row["fully_opaque_active_pixels"]==int(np.count_nonzero((img[...,3]==1.)&active))
            for key in ["pupil_area","partition_cells","nonempty_partition_cells","foreground_basis_weights","backing_basis_weights","correlated_joint_weights"]:
                assert abs(row[key]-met[key])<1e-12,(i,key,row[key],met[key])
            expected_work=W*H*6+met["active_pixels"]*(met["foreground_basis_weights"]+met["backing_basis_weights"]+met["correlated_joint_weights"])
            assert row["weighted_contributor_work"]==expected_work
            for key in ["relative_independent_pupil_area_error","max_relative_cell_area_error","independent_pupil_first_moment_error","max_normalized_weight_closure","max_independent_marginal_closure"]:
                assert row[key]<2e-11,(i,key,row[key])
            for role,src in data.items():
                tag="repair_region" if role=="region" else role
                assert row["input_rgba_f32le_sha256"][tag]==words_sha(src[i])
            assert row["output_rgba_f32le_sha256"]==words_sha(img)
            seen=np.abs(premul(img)-premul(wrong))
            assert abs(float(seen.max())-met["max_independent_blur_then_over_error"])<2e-6
            assert abs(float(seen[...,3].max())-met["correlated_vs_independent_alpha_error"])<2e-6
            rows.append(dict(frame=FIRST+i,words=int(ref.size),exact_green_words=int((img.view("u4")==ref.view("u4")).sum()),
                             max_green_rgba_error=err,oracle=met,native=row))
        # Verify nontrivial measured covariance, actual variable alpha,
        # and neutral coincident-source model. Detector never claims
        # point-identity of a generic filtered or feathered base.
        assert max(r["oracle"]["max_independent_blur_then_over_error"] for r in rows)>.2
        assert max(r["oracle"]["correlated_vs_independent_alpha_error"] for r in rows)>.08
        assert sum(r["oracle"]["correlated_difference_pixels"] for r in rows)>4000
        assert sum(r["oracle"]["zero_alpha_active_pixels"] for r in rows)>1000
        assert rows[-1]["oracle"]["correlated_difference_pixels"]==0
        reject("existing_destination","already exists",req)
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ing=c("ingest_verified_exr_sequence",directory=str(out/"coherent"),manifest_sha256=rr["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==N and c("verify_original_media")["verified"]==N
        for i,row in enumerate(ing["frames"]):assert row["decoded_straight_rgba_f32le_sha256"]==words_sha(actual[i])
        # Ordinary associated transparent replay from exact stored
        # straight sources: direct independent word-wise association.
        def replay(name):
            path=out/name
            r=c("export_scene_linear_exr_sequence",dest_dir=str(path),start_frame=0,frame_count=N,alpha_mode="associated")
            assert r["manifest_sha256"]==sha(path/"manifest.json") and r["transparent_canvas"]
            m=json.loads((path/"manifest.json").read_text());im=[]
            for row in m["frames"]:
                p=path/row["file"];assert sha(p)==row["sha256"]
                img,_=sdk_read(p);im.append(img)
            return np.stack(im)
        replayed=replay("timeline-replay");warm=replay("timeline-warm-replay")
        expected=premul(actual).astype(np.float32);expected[...,:3][expected[...,3]==0.]=0.
        replay_error=float(np.abs(replayed.astype(float)-expected).max())
        assert replay_error<2e-6 and np.array_equal(replayed.view("u4"),warm.view("u4"))
    wrong=np.stack(wrongs)
    stats=dict(native_words=sum(r["words"] for r in rows),exact_green_words=sum(r["exact_green_words"] for r in rows),
               max_green_rgba_error=max(r["max_green_rgba_error"] for r in rows),protected_exact_pixels=sum(r["native"]["protected_exact_pixels"] for r in rows),
               zero_alpha_active_pixels=sum(r["oracle"]["zero_alpha_active_pixels"] for r in rows),
               max_independent_blur_then_over_error=max(r["oracle"]["max_independent_blur_then_over_error"] for r in rows),
               max_independent_blur_alpha_error=max(r["oracle"]["correlated_vs_independent_alpha_error"] for r in rows),
               correlated_difference_pixels=sum(r["oracle"]["correlated_difference_pixels"] for r in rows),
               max_native_area_error=max(r["native"]["relative_independent_pupil_area_error"] for r in rows),
               max_native_first_moment_error=max(r["native"]["independent_pupil_first_moment_error"] for r in rows),
               max_native_marginal_error=max(r["native"]["max_independent_marginal_closure"] for r in rows),
               native_weighted_work=rr["aggregate_weighted_work"],negative_requests=len(negative),verified_ingest_frames=N,
               timeline_replay_max_associated_error=replay_error,warm_replay_exact_words=int(warm.size))
    panel(out,data,actual,wrong,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,
               pupil_vertices=PUPIL,signed_defocus_per_frame=FOCUS,stats=stats,rows=rows,
               native_receipt=rr,negative=negative,files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps(stats,indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

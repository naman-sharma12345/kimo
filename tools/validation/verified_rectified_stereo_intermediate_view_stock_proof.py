#!/usr/bin/env python3
"""Actual native intermediate-camera view/coverage proof on controlled CC0.

The native kernel partitions target pixels at rational source-cell
edges and uses reviewed actual stereo visibility/absence. This oracle
brute tests all q equal target microcells separately, and rounds actual
F32 integer-weighted radiance by integer arithmetic, not the native
geometry or floating-expansion procedure. A separately authored actual
stock scene provides a fully independent held-out intermediate camera,
including genuine double-occluded areas absent from both endpoint views.
No claim of recovered arbitrary photographed geometry.
"""
import argparse, copy, hashlib, json, os, sys, threading, time
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as stock_helper
from verified_mesh_warp_stock_proof import author,PROVENANCE,RATE,sha,sdk_read,sdk_write,preview

TOOL="synthesize_verified_rectified_stereo_intermediate_view_sequence"
W,H,N,FIRST=144,88,3,2101
PLANES=[14,8,2]
P,Q=2,5
CHANNELS=["KNOWN","EMPTY","UNKNOWN","SURFACE"]+[f"COV_D{d:03d}" for d in PLANES]
PARAM=dict(rectification_profile="parallel_common_focal_equal_principal_point_horizontal",
           surface_model="reviewed_opaque_front_parallel_piecewise_constant_camera_cells",
           radiance_model="reviewed_view_independent_scene_linear_radiance",
           rate_num=RATE[0],rate_den=RATE[1],common_focal_px=800.,baseline_meters=.06,
           disparities_near_to_far=PLANES,target_num=P,target_den=Q,
           max_pair_rgb_disagreement=0.,min_known_fraction=.65)
ROLES=["left","right","left_labels","right_labels"]


def rgba(rgb,a=1.):
    return np.dstack((rgb,np.broadcast_to(a,rgb.shape[:-1]))).astype(np.float32)


def world_scene(stock,i):
    # Wider actual stock textures supply source camera overscan.
    # All physical scene layers have separately authored true radiance
    # and occupancy on the common left-camera integer lattice.
    ww=W+20;stock_helper.W=ww;stock_helper.H=H
    yy,xx=np.mgrid[:H,:ww];x=xx+.5;y=yy+.5
    far=stock_helper.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.65+.38*i).astype(float)*1.10
    mid=stock_helper.stock_frame(stock,"mthood.webm" if i%2==0 else "speedboat.webm",1.05+.24*i).astype(float)*.82
    near=stock_helper.stock_frame(stock,"speedboat.webm" if i%2==1 else "mthood.webm",1.30+.20*i).astype(float)*1.05
    near+=np.array([.12,.005,-.015]);mid+=np.array([.015,.055,.03])
    # Stylized separate stock surfaces: foreground near vertical
    # ribbon/oval, middle curved plate, far stock backing.
    ne=(np.abs(x-(44.+i*3.+5.*np.sin(y*.11+i*.3)))<12.)&(y>8.)&(y<79.)
    ne|=((x-(116.+i*4.))**2/10.**2+(y-55.)**2/14.**2)<1.
    mi=((x-(98.-i*3.))**2/23.**2+(y-47.)**2/18.**2)<1.
    mi|=(x>29.)&(x<116.)&(np.abs(y-74.+3.*np.sin(x*.13))<3.)
    # True double-occluded pocket: near stripes seen on both endpoint
    # far rays, yet farther stock is exposed in the intermediate camera.
    # Endpoint near-cell separation is d_near-d_far=12 px.
    u=77+i
    ne[18:37,u:u+3]=True;ne[18:37,u+12:u+15]=True
    mi[16:39,u-7:u+20]=False
    fa=np.ones((H,ww),bool)
    # Deliberate actual empty space through ALL reviewed planes.
    fa[:10,5:23]=False;fa[H-8:,127:143]=False
    # Real controlled signed HDR/signed-zero color evidence.
    far[45:48,9:13,0]+=2.4;far[45:48,9:13,1]=-.2
    far[46:47,10:11,2]=-0.
    near[21:26,41:47,0]+=1.5
    # Stable known tiny-sign and large cancellation control on visible
    # far region, actual F32 values in a controlled stock derivative.
    far[52,17,0]=64.;far[52,18,0]=-64.;far[52,19,0]=np.float32(2**-149)
    return [(d,img.astype(np.float32),occ) for d,img,occ in zip(PLANES,[near,mid,far],[ne,mi,fa])]


def render_world(scene,num,den):
    # Independent full withheld renderer: at each sample of the true
    # destination microgrid, select nearest actual world surface with
    # plane-specific camera position, never use endpoint labels/photos.
    xx=np.arange(W*den,dtype=np.int64);den2=2*den
    lab=np.zeros((H,W*den),np.int16);img=np.zeros((H,W*den,3),np.float32)
    for d,texture,occ in scene:
        x=(2*xx+1+2*num*d)//den2
        present=occ[:,x]&(lab==0)
        lab[present]=d;img[present]=texture[:,x][present]
    return img,lab


def fixture(stock):
    data={k:[] for k in ROLES+["truth_rgb_micro","truth_label_micro","double_occluded_micro","scenes"]}
    for i in range(N):
        scene=world_scene(stock,i)
        truth,dl=render_world(scene,P,Q)
        # Real visible endpoint source cameras with exact integer shifts.
        l,ld=render_world(scene,0,1);r,rd=render_world(scene,1,1)
        l=rgba(l,(ld>0).astype(np.float32));r=rgba(r,(rd>0).astype(np.float32))
        ll=rgba(np.repeat(ld[...,None],3,axis=-1));rl=rgba(np.repeat(rd[...,None],3,axis=-1))
        # Actual independent source review exclusions; hidden words are
        # finite signed HDR and partial alpha, never evidence.
        ll[43:49,25+i:32+i]=0.;l[43:49,25+i:32+i]=[-0.,-98.,112.,0.4]
        rl[58:64,110-i:117-i]=0.;r[58:64,110-i:117-i]=[-70.,.2,99.,0.]
        # Independent geometry-only count of truly visible intermediate
        # surface locations hidden by nearer actual matter in BOTH
        # endpoint cameras (not just excluded review masks).
        x=np.arange(W*Q)
        both=np.zeros_like(dl,bool)
        for d in PLANES:
            xl=(2*x+1+2*P*d)//(2*Q);xr=(2*x+1-2*(Q-P)*d)//(2*Q)
            valid=(xl>=0)&(xl<W)&(xr>=0)&(xr<W)
            lc=ld[:,np.clip(xl,0,W-1)];rc=rd[:,np.clip(xr,0,W-1)]
            both|=(dl==d)&valid[None,:]&(lc>d)&(rc>d)
        for k,v in zip(ROLES,[l,r,ll,rl]):data[k].append(v)
        data["truth_rgb_micro"].append(truth);data["truth_label_micro"].append(dl)
        data["double_occluded_micro"].append(both)
        data["scenes"].append(scene)
    return {k:np.stack(v) if k!="scenes" else v for k,v in data.items()}


def f32_integer(bits):
    """Exact finite FLOAT32 as signed integer in units of 2^-149."""
    b=int(bits);e=(b>>23)&255;m=b&0x7fffff
    if e:m=(m|0x800000)<<(e-1)
    return -m if b>>31 else m


def round_int_to_f32_bits(n,den):
    """Independent integer nearest-even rounding of signed rational
    n/den in units of 2^-149; never uses native floating expansions."""
    if n==0:return 0
    sign=0x80000000 if n<0 else 0;n=abs(n)
    shift=max(0,n.bit_length()-den.bit_length()-23)
    while shift and n<den*(1<<(shift+23)):shift-=1
    while n>=den*(1<<(shift+24)):shift+=1
    step=den<<shift;m,rem=divmod(n,step)
    if 2*rem>step or 2*rem==step and m&1:m+=1
    if m>=1<<24:m>>=1;shift+=1
    if shift==0 and m<1<<23:return sign|m
    assert (1<<23)<=m<(1<<24)
    return sign|((shift+1)<<23)|(m-(1<<23))


def ratio_bits(n,den):
    return round_int_to_f32_bits(int(n)<<149,den)


def exact_picture(selected,lb,rb,lw,rw,q,p):
    # Independent exact rational integer oracle for every full output
    # F32 word, including cancellation/subnormal/negative-zero rules.
    out=np.zeros((H,W,4),np.uint32)
    lbits=lb.view("u4");rbits=rb.view("u4")
    sel=selected.reshape(H,W,q);lbits=lbits.reshape(H,W,q,3);rbits=rbits.reshape(H,W,q,3)
    lw=lw.reshape(H,W,q);rw=rw.reshape(H,W,q)
    for y in range(H):
        for x in range(W):
            vis=np.flatnonzero(sel[y,x]>0)
            n=len(vis)
            if not n:continue
            out[y,x,3]=ratio_bits(n,q)
            for c in range(3):
                vals=[];numer=0
                for a in vis:
                    if lw[y,x,a]:
                        w=int(lbits[y,x,a,c]);vals.append(w);numer+=f32_integer(w)*int(lw[y,x,a])
                    if rw[y,x,a]:
                        w=int(rbits[y,x,a,c]);vals.append(w);numer+=f32_integer(w)*int(rw[y,x,a])
                out[y,x,c]=vals[0] if all(w==vals[0] for w in vals) else round_int_to_f32_bits(numer,n*q)
    return out.view("f4")


def direct_oracle(left,right,ll,rl,param=PARAM,ground=None):
    # Brute every q equal microcell independently, not optimized native
    # breakpoint intervals. Explicit actual label semantics, separate
    # source raster coordinate lookup, direct camera evidence arrays.
    q=param["target_den"];p=param["target_num"];ds=param["disparities_near_to_far"]
    x=np.arange(W*q,dtype=np.int64);y=np.arange(H)[:,None]
    ld=np.where(ll[...,3]==1.,ll[...,0],-1).astype(np.int16)
    rd=np.where(rl[...,3]==1.,rl[...,0],-1).astype(np.int16)
    evidence=[];samples=[];max_pair=0.
    for d in ds:
        a=(2*x+1+2*p*d)//(2*q);b=(2*x+1-2*(q-p)*d)//(2*q)
        la=ld[:,np.clip(a,0,W-1)].copy();ra=rd[:,np.clip(b,0,W-1)].copy()
        la[:,(a<0)|(a>=W)]=-1;ra[:,(b<0)|(b>=W)]=-1
        lp=la==d;rp=ra==d;lf=(la>=0)&(la<d);rf=(ra>=0)&(ra<d)
        if np.any((lp&rf)|(rp&lf)):raise ValueError("actual presence/free-space contradiction")
        lc=left[:,np.clip(a,0,W-1),:3];rc=right[:,np.clip(b,0,W-1),:3]
        both=lp&rp
        if np.any(both):
            lvalues=lc[both];rvalues=rc[both]
            dif=np.abs(lvalues.astype(float)-rvalues);e=float(dif.max())
            gate=param["max_pair_rgb_disagreement"]
            if e>gate:raise ValueError("actual dual visible disagreement")
            # Exact threshold tie witness: independent integer F32
            # distance compared to the exact represented F64 gate.
            # Strictly smaller rounded differences cannot exceed gate.
            if gate>0.:
                gn,gd=float(gate).as_integer_ratio()
                edge=dif==gate
                for a,b in zip(lvalues.view("u4")[edge],rvalues.view("u4")[edge]):
                    if abs(f32_integer(a)-f32_integer(b))*gd>gn<<149:
                        raise ValueError("actual dual visible disagreement")
            max_pair=max(max_pair,e)
        evidence.append(np.where(lp|rp,1,np.where(lf|rf,0,-1)))
        samples.append((lp,rp,lc,rc))
    selected=np.zeros((H,W*q),np.int16);pending=np.ones_like(selected,bool)
    lb=np.zeros((H,W*q,3),np.float32);rb=lb.copy()
    lw=np.zeros_like(selected,np.int32);rw=lw.copy()
    for d,ev,(lp,rp,lc,rc) in zip(ds,evidence,samples):
        take=pending&(ev!=0);known=take&(ev==1);selected[take&~known]=-1;selected[known]=d
        lb[known]=lc[known];rb[known]=rc[known]
        lw[known&lp&rp]=q-p;rw[known&lp&rp]=p
        lw[known&lp&~rp]=q;rw[known&rp&~lp]=q
        pending&=~take
    counts=[(selected>=0),(selected==0),(selected<0),(selected>0)]+[(selected==d) for d in ds]
    raw=np.stack([m.reshape(H,W,q).sum(axis=-1)/q for m in counts],axis=-1).astype(np.float32)
    expected=exact_picture(selected,lb,rb,lw,rw,q,p)
    stats=dict(total_coverage_units=H*W*q,surface_coverage_units=int((selected>0).sum()),known_empty_units=int((selected==0).sum()),unknown_units=int((selected<0).sum()),
               single_left_surface_units=int(((selected>0)&(lw==q)).sum()),single_right_surface_units=int(((selected>0)&(rw==q)).sum()),
               dual_visible_surface_units=int(((selected>0)&(lw>0)&(rw>0)).sum()),plane_surface_units=[int((selected==d).sum()) for d in ds],
               fully_known_pixels=int((raw[...,0]==1.).sum()),fully_unknown_pixels=int((raw[...,2]==1.).sum()),max_observed_dual_visible_rgb_disagreement=max_pair,
               known_fraction=float((selected>=0).mean()))
    if ground is not None:
        truth,truth_d,both=ground
        supported=selected>=0
        stats["false_known_geometry_units"]=int(np.sum(supported&(selected!=truth_d)))
        stats["double_occluded_actual_visible_units"]=int(both.sum())
        stats["double_occluded_unknown_units"]=int((both&(selected<0)).sum())
        visible=selected>0
        # True controlled radiance, not inferred output colors.
        known_l=visible&(lw>0);known_r=visible&(rw>0)
        stats["wrong_actual_visible_witness_words"]=int((lb[known_l].view("u4")!=truth[known_l].view("u4")).sum()+(rb[known_r].view("u4")!=truth[known_r].view("u4")).sum())
    return expected,raw,selected,stats


def truth_picture(rgb,lab):
    # Unwithheld independently authored target physical picture.
    q=Q;vis=lab>0
    return exact_picture(lab,rgb,np.zeros_like(rgb),np.where(vis,q,0),np.zeros_like(lab),q,P)


def words_sha(x):return hashlib.sha256(np.asarray(x,"<f4").tobytes()).hexdigest()


def source(m):return dict(directory=str(m.parent),manifest_sha256=sha(m))
def tree_hashes(path):return {str(p.relative_to(path)):sha(p) for p in path.rglob("*") if p.is_file()}


def read_outputs(directory,param):
    m=json.loads((directory/"manifest.json").read_text())
    channels=["KNOWN","EMPTY","UNKNOWN","SURFACE"]+[f"COV_D{d:03d}" for d in param["disparities_near_to_far"]]
    assert m["schema"]=="kimo.verified_rectified_stereo_intermediate_view.1" and m["domain"]=="raw_non_color_coverage_utility"
    assert m["channels"]==channels and m["interleaved_f32le_hash_order"]==channels
    assert m["rate"]=={"num":RATE[0],"den":RATE[1]} and m["coverage_denominator"]==param["target_den"]
    assert [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+N))
    raw=[]
    for row in m["frames"]:
        f=directory/row["file"];assert f.stat().st_size==row["bytes"] and sha(f)==row["sha256"]
        with OpenEXR.File(str(f),separate_channels=True) as ex:
            h=ex.header();c=ex.channels()
            assert h["name"] in ("data-aov",b"data-aov") and "chromaticities" not in h and "whiteLuminance" not in h
            assert h["kimoPlateFrame"]==row["frame"] and (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==RATE
            assert set(c)==set(channels) and all(c[k].pixels.dtype==np.float32 and c[k].pixels.shape==(H,W) for k in channels)
            a=np.stack([c[k].pixels for k in channels],axis=-1)
        assert words_sha(a)==row["interleaved_raw_f32le_sha256"];raw.append(a)
    vm=json.loads((directory/"view"/"manifest.json").read_text());view=[]
    assert vm["rate"]==m["rate"] and vm["alpha"]=="straight" and vm["storage"]=="float32"
    assert [r["frame"] for r in vm["frames"]]==list(range(FIRST,FIRST+N))
    for row in vm["frames"]:
        f=directory/"view"/row["file"];assert f.stat().st_size==row["bytes"] and sha(f)==row["sha256"]
        a,h=sdk_read(f)
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==row["frame"] and (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==RATE
        view.append(a)
    assert m["view"]["manifest_sha256"]==sha(directory/"view"/"manifest.json")
    return m,np.stack(raw),np.stack(view)


def compare(out,receipt,roles,param,ground_data=None):
    m,raw,actual=read_outputs(out,param);rows=[];expected=[]
    assert receipt["published"] and receipt["manifest_sha256"]==sha(out/"manifest.json") and receipt["provenance_sha256"]==sha(out/"provenance.json")
    assert Path(receipt["view"]["directory"])==out/"view" and receipt["view"]["manifest_sha256"]==sha(out/"view"/"manifest.json")
    assert receipt["view"]["provenance_sha256"]==sha(out/"view"/"provenance.json")
    # Independent enumerate source-index transitions across one target
    # pixel, rather than using the producer's rational residue formula.
    q=param["target_den"];p=param["target_num"];ds=param["disparities_near_to_far"]
    signatures=[tuple(v for d in ds for v in ((2*j+1+2*p*d)//(2*q),(2*j+1-2*(q-p)*d)//(2*q))) for j in range(q)]
    spans=1+sum(a!=b for a,b in zip(signatures,signatures[1:]))
    for i in range(N):
        ground=None if ground_data is None else tuple(ground_data[k][i] for k in ("truth_rgb_micro","truth_label_micro","double_occluded_micro"))
        ex,er,es,st=direct_oracle(*(roles[k][i] for k in ROLES),param,ground=ground)
        a=actual[i];r=raw[i];row=receipt["frame_metrics"][i]
        assert np.array_equal(r.view("u4"),er.view("u4")),(i,"raw",int((r.view("u4")!=er.view("u4")).sum()))
        assert np.array_equal(a.view("u4"),ex.view("u4")),(i,"view",int((a.view("u4")!=ex.view("u4")).sum()),float(np.abs(a.astype(float)-ex).max()))
        assert row["source_frame"]==FIRST+i and row["view_straight_rgba_f32le_sha256"]==words_sha(a)
        assert row["raw_interleaved_f32le_sha256"]==words_sha(r)
        assert receipt["raw_frames"][i]["interleaved_raw_f32le_sha256"]==words_sha(r)
        for role in ROLES:assert row["input_rgba_f32le_sha256"][role]==words_sha(roles[role][i])
        for k in ("total_coverage_units","surface_coverage_units","known_empty_units","unknown_units","single_left_surface_units","single_right_surface_units","dual_visible_surface_units","plane_surface_units","fully_known_pixels","fully_unknown_pixels","max_observed_dual_visible_rgb_disagreement"):
            assert row[k]==st[k],(i,k,row[k],st[k])
        assert abs(row["known_fraction"]-st["known_fraction"])<1e-15
        assert row["coverage_denominator"]==q and row["target_intervals"]==W*H*spans and row["plane_tests"]==W*H*spans*len(ds)
        if ground is not None:
            assert st["false_known_geometry_units"]==st["wrong_actual_visible_witness_words"]==0
            assert st["double_occluded_actual_visible_units"]>0 and st["double_occluded_actual_visible_units"]==st["double_occluded_unknown_units"]
        rows.append(dict(frame=FIRST+i,raw_exact_f32_words=int(r.size),view_exact_f32_words=int(a.size),oracle=st,native=row))
        expected.append(ex)
    assert receipt["aggregate_plane_tests"]==sum(r["native"]["plane_tests"] for r in rows)
    assert receipt["decoded_role_plane_pixel_samples"]==W*H*N*(5+len(CHANNELS))
    return actual,raw,rows


def contact_panel(out,data,a,r,stats):
    canvas=Image.new("RGB",(1500,735),"#111a24");draw=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    draw.text((16,8),"KIMO / Reviewed stereo intermediate-camera plate reprojection",font=title,fill="#edf5fa")
    draw.text((16,44),"Real CC0 controlled stock layers; actual per-camera visibility and measured free-space evidence. Camera at 2/5 of the left/right baseline.",font=body,fill="#b1cbd9")
    for i in range(2):
        y=94+i*270
        truth=truth_picture(data["truth_rgb_micro"][i],data["truth_label_micro"][i])
        blend=(.6*data["left"][i]+.4*data["right"][i]).astype(np.float32)
        pictures=[("Actual left camera",data["left"][i]),("Actual right camera",data["right"][i]),
                  ("Naive crossfade (wrong)",blend),("Actual native novel view",a[i]),("Independent true target",truth)]
        for j,(label,img) in enumerate(pictures):
            x=16+j*295;draw.text((x,y-21),label,font=body,fill="#e5f1f5")
            canvas.paste(preview(img).resize((282,172),Image.Resampling.NEAREST),(x,y))
        draw.text((16,y+193),f"Frame {FIRST+i}: target can expose actual scene matter hidden in BOTH source cameras. Native explicitly leaves that unsupported area transparent.",font=body,fill="#bad7dd")
    draw.text((16,661),f"Known coverage {stats['known_fraction']*100:.2f}%; all {stats['true_double_occluded_units']:,} actual doubly hidden target microcells remain unknown. {stats['false_known_geometry_units']} false-known geometry.",font=body,fill="#c5e6d8")
    draw.text((16,691),"Display/checker only. Exact independently authored conditional camera model; no arbitrary photographed 3D reconstruction or invented occlusion.",font=body,fill="#aac7d1")
    canvas.save(out/"comparison.png")
    # Closeup actual unknown disocclusion; show separate data coverage.
    truth=truth_picture(data["truth_rgb_micro"][0],data["truth_label_micro"][0])
    mask=data["double_occluded_micro"][0].reshape(H,W,Q).sum(axis=2)>0
    yy,xx=np.argwhere(mask).T;y0=max(0,int(yy.min())-5);y1=min(H,int(yy.max())+6);x0=max(0,int(xx.min())-7);x1=min(W,int(xx.max())+8)
    # Most true double-occlusion is the deliberate pair of near stripes;
    # crop around their central authored pocket for visual legibility.
    y0,y1=14,43;x0,x1=69,95
    raw=r[0];cov=np.stack((raw[...,2],raw[...,1],raw[...,3]*.35,np.ones((H,W),np.float32)),axis=-1)
    d=Image.new("RGB",(1200,450),"#111a24");dt=ImageDraw.Draw(d)
    dt.text((16,8),"Disocclusion is explicit unknown, never invented farther content",font=title,fill="#edf5fa")
    for j,(label,img) in enumerate([("Actual left ROI",data["left"][0]),("Actual native intermediate ROI",a[0]),("Actual native coverage (red UNKNOWN)",cov),("Independent withheld target ROI",truth)]):
        x=16+j*295;dt.text((x,62),label,font=body,fill="#e5f1f5")
        d.paste(preview(img[y0:y1,x0:x1]).resize((282,282),Image.Resampling.NEAREST),(x,85))
    dt.text((16,397),f"Every {stats['true_double_occluded_units']:,} actual target microcell occluded in both original cameras remains UNKNOWN. Transparent is not a guessed matte.",font=body,fill="#ebc5c2")
    dt.text((16,420),"Other known-empty rays are transparent as well but independently encoded in the raw non-color coverage utility.",font=body,fill="#aac7d1")
    d.save(out/"disocclusion-detail.png")


def run(binary,stock,out):
    out.mkdir();data=fixture(stock);roles={k:data[k] for k in ROLES};manifests={}
    for k,imgs in roles.items():
        path,decoded,_=author(out/k,imgs,FIRST);assert np.array_equal(np.stack(decoded).view("u4"),imgs.view("u4"));manifests[k]=path
    request=dict(**{k:source(p) for k,p in manifests.items()},dest_dir=str(out/"intermediate"),**PARAM)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    negative={}
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,arg):
            dest=Path(arg["dest_dir"]);baseline=c("get_project");listing={p.name for p in out.iterdir()}
            old=tree_hashes(dest) if dest.exists() else None
            try:c(TOOL,**arg)
            except KimoError as e:
                assert any(v in str(e) for v in (needle if isinstance(needle,tuple) else (needle,))),(label,str(e));negative[label]=str(e)
            else:raise AssertionError("unexpected success "+label)
            assert c("get_project")==baseline and {p.name for p in out.iterdir()}==listing
            if old is not None:assert tree_hashes(dest)==old
        def modified(label,role,edit,frame=0,first=FIRST):
            rr=dict(roles);a=roles[role].copy();edit(a[frame]);rr[role]=a
            path,_,_=author(out/(label+"-input"),a,first)
            arg=dict(request,**{role:source(path)},dest_dir=str(out/("refused-"+label)))
            return arg,rr
        bad=copy.deepcopy(request);bad["left"]["manifest_sha256"]="0"*64
        reject("bad_manifest_pin","manifest SHA256 mismatch",bad)
        reject("canonical_role_alias","distinct actual canonical role directories",dict(request,right=request["left"]))
        alias=out/"hardlinked-right-labels";alias.mkdir();mp=alias/"manifest.json"
        mp.write_bytes(manifests["left_labels"].read_bytes())
        for f in manifests["left_labels"].parent.glob("*.exr"):
            os.link(f,alias/f.name);assert os.path.samefile(f,alias/f.name)
        reject("physical_role_alias","distinct physical source files",dict(request,right_labels=source(mp)))
        reject("wrong_rectification","stereo view request",dict(request,rectification_profile="guess"))
        reject("unsupported_surface_model","stereo view request",dict(request,surface_model="general_3d"))
        reject("unsupported_radiance_model","stereo view request",dict(request,radiance_model="specular_view_dependent"))
        reject("wrong_source_clock","exact synchronized",dict(request,rate_num=25,rate_den=1))
        reject("wrong_source_frame_identity","exact synchronized",modified("clock","right",lambda a:None,first=FIRST+1)[0])
        reject("invalid_disparity_order","strict near-to-far",dict(request,disparities_near_to_far=[2,8,14]))
        reject("duplicate_plane","strict near-to-far",dict(request,disparities_near_to_far=[14,8,8,2]))
        reject("one_plane","2..8 distinct",dict(request,disparities_near_to_far=[2]))
        reject("endpoint_extrapolation","strict interior rational",dict(request,target_num=5))
        reject("unreduced_target_clock","strict interior rational",dict(request,target_num=4,target_den=10))
        reject("invalid_physical_baseline","reviewed physical focal/baseline",dict(request,baseline_meters=0.))
        reject("invalid_radiance_gate","bounded RGB-agreement",dict(request,max_pair_rgb_disagreement=.5))
        reject("required_full_coverage","below reviewed minimum",dict(request,min_known_fraction=1.))
        # Actual frame 1 coverage rounds UP as a Python F64 quotient;
        # do not admit the reviewed exact fraction just below that gate.
        _,_,_,exact_coverage=direct_oracle(*(roles[ro][1] for ro in ROLES))
        gate=exact_coverage["known_fraction"];gn,gd=gate.as_integer_ratio()
        units=exact_coverage["total_coverage_units"]-exact_coverage["unknown_units"]
        assert units*gd<gn*exact_coverage["total_coverage_units"]
        reject("actual_coverage_roundup_boundary",f"stereo view frame {FIRST+1}: stereo view actual known coverage",dict(request,min_known_fraction=gate))
        y,x=int(20),int(18)
        assert roles["left_labels"][0,y,x,0]>0 and roles["left_labels"][0,y,x,3]==1.
        reject("noncanonical_label","canonical RGB disparity",modified("bad-label","left_labels",lambda a:a.__setitem__((y,x,1),.5))[0])
        reject("unknown_label_payload","canonical RGB disparity",modified("bad-unknown","left_labels",lambda a:a.__setitem__((y,x,3),0.))[0])
        reject("unreviewed_visible_disparity","not in reviewed disparity planes",modified("unreviewed-label","left_labels",lambda a:a.__setitem__((y,x,slice(None,3)),5.))[0])
        reject("partial_visible_picture","actual opaque bounded signed HDR",modified("visible-alpha","left",lambda a:a.__setitem__((y,x,3),.4))[0])
        reject("unbounded_visible_picture","actual opaque bounded signed HDR",modified("visible-range","left",lambda a:a.__setitem__((y,x,0),65.))[0])
        ey,ex=map(int,np.argwhere((roles["left_labels"][0,...,0]==0.)&(roles["left_labels"][0,...,3]==1.))[0])
        reject("known_empty_nonzero_alpha","reviewed empty ray requires actual zero picture alpha",modified("false-empty","left",lambda a:a.__setitem__((ey,ex,3),1.))[0])
        # Deliberate physical presence/free-space contradiction between
        # two actual directly checked endpoint rays.
        ld=roles["left_labels"][0,...,0];rd=roles["right_labels"][0,...,0]
        found=None
        for yy in range(12,H-12):
            for xx in range(PLANES[0],W-8):
                bx=xx-PLANES[0]
                if ld[yy,xx]==PLANES[-1] and rd[yy,bx]<PLANES[0] and roles["right_labels"][0,yy,bx,3]==1.:
                    found=(yy,xx);break
            if found:break
        assert found is not None
        cy,cx=found
        bad,br=modified("contradiction","left_labels",lambda a:a.__setitem__((cy,cx,slice(None,3)),PLANES[0]))
        try:direct_oracle(*(br[k][0] for k in ROLES))
        except ValueError as e:assert "presence/free-space contradiction" in str(e)
        else:raise AssertionError("independent fixture did not contain actual contradiction")
        reject("actual_presence_absence_contradiction","presence/free-space contradiction",bad)
        # Truly corresponding visible location, not arbitrary mismatched
        # RGB. Strict 0 gate refuses; small reviewed positive gate uses
        # actual endpoint weighted terms and exact integer oracle.
        dy,dx=next((yy,xx) for yy in range(12,H-12) for xx in range(5,W-20)
                   if rd[yy,xx] in PLANES and roles["right_labels"][0,yy,xx,3]==1.
                   and ld[yy,xx+int(rd[yy,xx])]==rd[yy,xx] and roles["left_labels"][0,yy,xx+int(rd[yy,xx]),3]==1.)
        mismatch,mr=modified("small-actual-rgb-mismatch","right",lambda a:a.__setitem__((dy,dx,0),a[dy,dx,0]+np.float32(.0004)))
        reject("actual_dual_radiance_mismatch","actual dual visible radiance disagreement",mismatch)
        # Tiny signed F32 subnormal must not disappear when exact
        # dual-camera color difference is just above a reviewed F64 gate.
        d=int(rd[dy,dx]);lx=dx+d
        left_gate=roles["left"].copy();right_gate=roles["right"].copy()
        left_gate[0,dy,lx,0]=np.float32(.03125);right_gate[0,dy,dx,0]=-np.float32(2**-149)
        gate_roles=dict(roles,left=left_gate,right=right_gate)
        gate_req=dict(request,max_pair_rgb_disagreement=.03125,dest_dir=str(out/"refused-rgb-exact-boundary"))
        for role in ("left","right"):
            mp,_,_=author(out/("exact-rgb-boundary-"+role),gate_roles[role],FIRST);gate_req[role]=source(mp)
        assert abs(float(left_gate[0,dy,lx,0])-float(right_gate[0,dy,dx,0]))==.03125
        try:direct_oracle(*(gate_roles[role][0] for role in ROLES),dict(PARAM,max_pair_rgb_disagreement=.03125))
        except ValueError as e:assert "actual dual visible disagreement" in str(e)
        else:raise AssertionError("integer oracle accepted exact subnormal-threshold violation")
        reject("actual_dual_rgb_subnormal_threshold","actual dual visible radiance disagreement",gate_req)
        c("set_limits",max_samples=100)
        try:reject("decoded_role_plane_budget","bounded decoded source/view/raw plane work",request)
        finally:c("set_limits",max_samples=None)
        original=manifests["left"].parent/f"frame_{FIRST:08d}.exr";st=original.stat();old=original.read_bytes()
        decoy=out/"same-stat-decoy.exr";changed=roles["left"][0].copy();changed[y,x,0]+=.125;sdk_write(decoy,changed,FIRST);new=decoy.read_bytes();assert len(new)==len(old)
        try:
            original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
            reject("actual_original_same_stat_pin","reviewed SHA256",request)
        finally:
            original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        done=threading.Event();stop=threading.Event();errors=[]
        def source_race():
            try:
                until=time.monotonic()+90.
                while not stop.is_set() and time.monotonic()<until:
                    if any((a/f"frame_{FIRST:08d}.exr").exists() for a in out.glob(".kimo-stereo-view-utility-*")):
                        original.write_bytes(new);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns));done.set();return
                    time.sleep(.0005)
            except BaseException as e:errors.append(str(e))
        thread=threading.Thread(target=source_race);thread.start()
        try:
            reject("late_consumed_original","reviewed SHA256",dict(request,dest_dir=str(out/"refused-late-original")))
            assert done.is_set() and not errors,(done.is_set(),errors)
        finally:
            stop.set();thread.join();original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        # Mutate actual staged output only after outer manifest+provenance
        # exist and a duplicate live original descriptor witnesses final
        # source verification. Do not let a slow source rehash follow
        # the last output identity gate.
        proc=Path(f"/proc/{k.p.pid}/fd")
        source_paths={str(f) for m in manifests.values() for f in m.parent.glob("*.exr")}
        witnessed={}
        for mode,needle in [("raw","staged raw utility bytes changed"),("extra","staged view contains an unexpected member"),("view","staged view frame changed")]:
            done=threading.Event();stop=threading.Event();errors=[]
            def output_race():
                try:
                    end=time.monotonic()+90
                    while not stop.is_set() and time.monotonic()<end:
                        parents=[a for a in out.glob(".kimo-stereo-view-utility-*") if (a/"manifest.json").is_file() and (a/"provenance.json").is_file()]
                        if parents:
                            active=None
                            if proc.is_dir():
                                seen=set()
                                for e in os.scandir(proc):
                                    try:target=os.readlink(e.path)
                                    except FileNotFoundError:continue
                                    if target in source_paths:
                                        if target in seen:active=target;break
                                        seen.add(target)
                                if active is None:
                                    time.sleep(.0002);continue
                            else:active="final outer documents exist"
                            folder=parents[0]
                            if mode=="extra":(folder/"view"/"unexpected-extra").write_bytes(b"unreviewed")
                            else:
                                target=(folder if mode=="raw" else folder/"view")/f"frame_{FIRST:08d}.exr";st2=target.stat()
                                with target.open("r+b") as ff:
                                    ff.seek(-1,2);last=ff.read(1);ff.seek(-1,2);ff.write(bytes([last[0]^1]))
                                os.utime(target,ns=(st2.st_atime_ns,st2.st_mtime_ns))
                            witnessed[mode]=active;done.set();return
                        time.sleep(.0002)
                except BaseException as e:errors.append(str(e))
            thread=threading.Thread(target=output_race);thread.start()
            try:
                reject("late_staged_"+mode,needle,dict(request,dest_dir=str(out/("refused-late-"+mode))))
                assert done.is_set() and not errors,(done.is_set(),errors)
            finally:stop.set();thread.join()
        baseline=c("get_project");rr=c(TOOL,**request);assert c("get_project")==baseline
        actual,raw,rows=compare(out/"intermediate",rr,roles,PARAM,data)
        reject("occupied_destination","already exists",request)
        # Small witnessed actual pair difference, same exact source
        # weight model rather than caller-supplied synthetic colors.
        near_param=dict(PARAM,max_pair_rgb_disagreement=.001)
        near_req=dict(mismatch,max_pair_rgb_disagreement=.001,dest_dir=str(out/"measured-pair-tolerance"))
        near=c(TOOL,**near_req);near_view,_,near_rows=compare(out/"measured-pair-tolerance",near,mr,near_param)
        assert max(r["native"]["max_observed_dual_visible_rgb_disagreement"] for r in near_rows)>0.
        assert np.any(near_view.view("u4")!=actual.view("u4"))
        # Distinct all-unknown actual labels (identical words, physically
        # distinct files). Independent clear-ray control is different:
        # actual alpha zero + known-empty labels, no unknown rays.
        neutral_receipts={};neutral_rows={}
        for mode in ("unknown","empty"):
            ar=dict(roles);req=dict(request,dest_dir=str(out/("all-"+mode)),min_known_fraction=0.)
            for role in ("left_labels","right_labels"):
                a=np.zeros_like(roles[role])
                if mode=="empty":a[...,3]=1.
                ar[role]=a;mp,_,_=author(out/(mode+"-"+role),a,FIRST);req[role]=source(mp)
            assert not os.path.samefile(Path(req["left_labels"]["directory"])/f"frame_{FIRST:08d}.exr",Path(req["right_labels"]["directory"])/f"frame_{FIRST:08d}.exr")
            assert req["left_labels"]["manifest_sha256"]==req["right_labels"]["manifest_sha256"]
            if mode=="empty":
                for role in ("left","right"):
                    a=roles[role].copy();a[...,3]=0.;ar[role]=a
                    mp,_,_=author(out/(mode+"-"+role),a,FIRST);req[role]=source(mp)
            x=c(TOOL,**req);nv,nr,nrows=compare(out/("all-"+mode),x,ar,dict(PARAM,min_known_fraction=0.))
            assert np.all(nv.view("u4")==0) and np.all(nr[...,3:]==0.)
            if mode=="unknown":assert np.all(nr[...,0]==0.) and np.all(nr[...,1]==0.) and np.all(nr[...,2]==1.)
            else:assert np.all(nr[...,0]==1.) and np.all(nr[...,1]==1.) and np.all(nr[...,2]==0.)
            neutral_receipts[mode]=x;neutral_rows[mode]=nrows
        # Route numerical SURFACE and KNOWN as explicit raw data; raw
        # manifest itself must never masquerade as a scene-linear picture.
        routed=out/"routed-surface-known.exr"
        c("extract_exr_channels",source_path=str(out/"intermediate"/f"frame_{FIRST:08d}.exr"),path=str(routed),part_index=0,
          channels=dict(r="SURFACE",g="SURFACE",b="SURFACE",a="KNOWN"),domain="data",alpha_mode="straight")
        rv,rh=sdk_read(routed);exp=np.stack([raw[0,...,3]]*3+[raw[0,...,0]],axis=-1)
        assert np.array_equal(rv.view("u4"),exp.view("u4")) and "chromaticities" not in rh
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1])
        c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"];before=c("get_project")
        try:c("ingest_verified_exr_sequence",directory=str(out/"intermediate"),manifest_sha256=rr["manifest_sha256"],track_id=track,record_start_frame=0)
        except KimoError as e:negative["raw_not_picture_manifest"]=str(e)
        else:raise AssertionError("raw coverage utility admitted as a scene-linear picture")
        assert c("get_project")==before
        ing=c("ingest_verified_exr_sequence",directory=rr["view"]["directory"],manifest_sha256=rr["view"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==N and c("verify_original_media")["verified"]==N
        for i,row in enumerate(ing["frames"]):assert row["decoded_straight_rgba_f32le_sha256"]==words_sha(actual[i])
        def replay(name):
            path=out/name
            r=c("export_scene_linear_exr_sequence",dest_dir=str(path),start_frame=0,frame_count=N,alpha_mode="associated")
            assert r["manifest_sha256"]==sha(path/"manifest.json") and r["transparent_canvas"]
            m=json.loads((path/"manifest.json").read_text());a=[]
            for row in m["frames"]:
                f=path/row["file"];assert sha(f)==row["sha256"]
                img,_=sdk_read(f);a.append(img)
            return np.stack(a)
        first=replay("timeline-replay");warm=replay("timeline-warm-replay")
        exp=actual.copy();exp[...,:3]*=exp[...,3,None];exp[...,:3][exp[...,3]==0.]=0.
        replay_err=float(np.abs(first.astype(float)-exp).max())
        assert replay_err<2e-6 and np.array_equal(first.view("u4"),warm.view("u4"))
    # Native actual image vs independently withheld complete target at
    # fully observed opaque pixels; contrast naive source screen dissolve.
    true=np.stack([truth_picture(data["truth_rgb_micro"][i],data["truth_label_micro"][i]) for i in range(N)])
    valid=(raw[...,0]==1.)&(actual[...,3]==1.)&(true[...,3]==1.)
    assert np.array_equal(actual[valid].view("u4"),true[valid].view("u4"))
    blend=.6*roles["left"]+.4*roles["right"]
    blend_err=float(np.abs(blend[valid].astype(float)-true[valid]).mean())
    assert blend_err>0.01
    total=sum(r["oracle"]["total_coverage_units"] for r in rows);unknown=sum(r["oracle"]["unknown_units"] for r in rows)
    stats=dict(raw_exact_f32_words=sum(r["raw_exact_f32_words"] for r in rows),view_exact_f32_words=sum(r["view_exact_f32_words"] for r in rows),
               total_microcells=total,surface_units=sum(r["oracle"]["surface_coverage_units"] for r in rows),
               empty_units=sum(r["oracle"]["known_empty_units"] for r in rows),unknown_units=unknown,known_fraction=(total-unknown)/total,
               false_known_geometry_units=sum(r["oracle"]["false_known_geometry_units"] for r in rows),
               wrong_actual_visible_witness_words=sum(r["oracle"]["wrong_actual_visible_witness_words"] for r in rows),
               true_double_occluded_units=sum(r["oracle"]["double_occluded_actual_visible_units"] for r in rows),
               preserved_double_occluded_unknown_units=sum(r["oracle"]["double_occluded_unknown_units"] for r in rows),
               true_target_complete_visible_exact_pixels=int(valid.sum()),naive_crossfade_mean_absolute_error=blend_err,
               max_accepted_pair_control_disagreement=max(r["native"]["max_observed_dual_visible_rgb_disagreement"] for r in near_rows),
               pair_control_exact_view_f32_words=int(near_view.size),negative_requests=len(negative),late_output_race_witnesses=len(witnessed),
               routed_exact_f32_words=int(rv.size),verified_view_ingest_frames=N,timeline_associated_max_error=replay_err,warm_replay_exact_words=int(warm.size))
    contact_panel(out,data,actual,raw,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,request_params=PARAM,
               scope="Controlled real CC0 stock surfaces with authored physical stereo plane labels and independent fully withheld camera rendering, not inferred photographed 3D. Unknown hidden content remains unknown.",
               stats=stats,rows=rows,native_receipt=rr,actual_pair_tolerance_receipt=near,pair_tolerance_rows=near_rows,
               neutral_receipts=neutral_receipts,neutral_rows=neutral_rows,negative=negative,late_output_race_witness=witnessed,files_sha256=tree_hashes(out))
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(stats,indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

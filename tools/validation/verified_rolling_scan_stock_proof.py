#!/usr/bin/env python3
"""Native calibrated rolling scan correction/matchback on controlled CC0 derivatives.

A destination-first oracle inverts the exact known row knots, integrates
actual associated sample-center tent reconstructions horizontally, and
uses Gauss2 on intervals split at *all* actual vertical source knot and
horizontal source-cell crossing events. The integrand is piecewise cubic,
so this is exact polynomial quadrature, not a sampled source blur kernel.
No claim of recovering a photographed camera trajectory or exact
roundtrip identity of resampled pictures.
"""
import argparse
import copy
import fractions
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import calibrated_refractive_backing_stock_proof as plate
from verified_mesh_warp_stock_proof import author, PROVENANCE, RATE, sha, sdk_read, sdk_write, output_files, preview

TOOL="warp_verified_rolling_scan_sequence"
W,H,N,FIRST=160,96,3,1501
READOUT=(1,48);REFERENCE=(1,2)
MOTIONS=[([1152.,288.],[165888.,-41472.]),([-864.,-144.],[-124416.,20736.]),([0.,0.],[0.,0.])]
SCANS=("top_to_bottom","bottom_to_top")
OPS=("rectify","matchback")
GAUSS=(.5-.5/np.sqrt(3.),.5+.5/np.sqrt(3.))


def knots(h,i,scan):
    """Independent exact rational scan time and analytic displacement."""
    v,a=MOTIONS[i]
    y2=[0,*range(1,2*h,2),2*h]
    q=np.array(y2,np.float64)*.5
    t=[(fractions.Fraction(k if scan==SCANS[0] else 2*h-k,2*h)-fractions.Fraction(*REFERENCE))*fractions.Fraction(*READOUT) for k in y2]
    delta=np.array([[float(fractions.Fraction(v[j])*z+fractions.Fraction(a[j])*z*z/2) for j in range(2)] for z in t])
    ideal_y=q-delta[:,1];shift=-delta[:,0]
    assert np.all(np.diff(ideal_y)>0)
    return q,ideal_y,shift,np.array([float(z) for z in t])


def opaque(rgb):
    return np.concatenate((np.asarray(rgb,np.float32),np.ones((*rgb.shape[:-1],1),np.float32)),axis=-1)


def fixture(stock):
    plate.W=W;plate.H=H
    photos=[]
    y,x=np.mgrid[:H,:W]
    for i in range(N):
        rgb=plate.stock_frame(stock,"speedboat.webm" if i%2==0 else "mthood.webm",.85+.35*i).astype(float)
        # Known straight vertical HDR reference strips on actual stock
        # provide a visible physical line-straightness witness.
        for xc in (36,116):
            line=np.abs(x+.5-xc)<1.51
            rgb[line,0]+=8.
            rgb[line,2]+=.3
        rgb[H//2+8:H//2+12,75:90,1]=-.25
        a=np.ones((H,W),np.float64)
        if i==1:
            # Controlled partial alpha and hidden signed source RGB where
            # exactly transparent; line regions remain independently opaque.
            a[:10,:19]=0.;rgb[:10,:19]=[100.,-90.,70.]
            a[74:90,72:92]=.4
        if i==2:a[18:32,70:83]=.55
        photos.append(np.dstack((rgb,a)).astype(np.float32))
    return np.stack(photos)


def rolling_samples(img,i,scan):
    # Independently author instantaneous actual rolling row sample centers
    # from a known continuous edge-clamped stock sample reconstruction.
    h,w=img.shape[:2];q,y,shift,_=knots(h,i,scan)
    sy=y[1:-1,None]+np.zeros((h,w));sx=np.arange(w)[None,:]+.5+shift[1:-1,None]
    ok=(sx>=0.)&(sx<=w)&(sy>=0.)&(sy<=h)
    u=np.clip(sx-.5,0,w-1);v=np.clip(sy-.5,0,h-1)
    x0=u.astype(int);y0=v.astype(int);x1=np.minimum(x0+1,w-1);y1=np.minimum(y0+1,h-1)
    fu=(u-x0)[...,None];fv=(v-y0)[...,None]
    prem=img.astype(float);prem[...,:3]*=prem[...,3,None]
    res=prem[y0,x0]*(1-fu)*(1-fv)+prem[y0,x1]*fu*(1-fv)+prem[y1,x0]*(1-fu)*fv+prem[y1,x1]*fu*fv
    res[~ok]=0.
    rgb=np.divide(res[...,:3],res[...,3,None],out=np.zeros_like(res[...,:3]),where=res[...,3,None]>0.)
    return np.dstack((rgb,res[...,3])).astype(np.float32)


def row_prefix(tex):
    h,w=tex.shape[:2];x=np.r_[0.,np.arange(w)+.5,float(w)]
    # Sample reconstruction endpoint clamping is inside the actual
    # source raster; no reconstruction beyond its geometry.
    z=np.concatenate((tex[:,:1],tex,tex[:,-1:]),axis=1)
    width=np.diff(x)[None,:,None]
    a=np.concatenate((np.zeros((h,1,4)),np.cumsum((z[:,:-1]+z[:,1:])*width*.5,axis=1)),axis=1)
    slope=(z[:,1:]-z[:,:-1])/width
    return x,z,a,slope


def area_oracle(img,i,scan,op):
    """Independent destination-first exact piecewise cubic integration.

    At destination Y evaluate the actual source row coordinate and
    horizontal offset. Split every output-row slab at source row-center
    crossing events and all half-integer shift crossings (a superset of
    every destination pixel's inverse horizontal tent boundary crossing).
    Then integrate the x tent antiderivative exactly with positive
    two-point Gauss on each resulting vertical interval.
    """
    h,w=img.shape[:2];q,y,s,_=knots(h,i,scan)
    if op=="rectify":destination=y;source=q;add=-s
    else:destination=q;source=y;add=s
    prem=img.astype(np.float64);prem[...,:3]*=prem[...,3,None]
    x,z,prefix,slope=row_prefix(prem)
    ycenters=np.r_[0.,np.arange(h)+.5,float(h)]
    xedges=np.arange(w+1,dtype=np.float64)
    result=np.zeros((h,w,4));coverage=np.zeros((h,w));events=0

    def antiderivative(iy,e):
        cl=np.clip(e,0,w);j=np.searchsorted(x,cl,side="right").clip(1,len(x)-1)-1
        d=(cl-x[j])[:,None]
        return prefix[iy,j]+z[iy,j]*d+slope[iy,j]*(.5*d*d)

    for k in range(len(destination)-1):
        da,db=destination[k:k+2];sa,sb=source[k:k+2];a,b=add[k:k+2]
        ylo=max(0,int(np.floor(da)));yhi=min(h,int(np.ceil(db)))
        dyd=(sb-sa)/(db-da);dxd=(b-a)/(db-da)
        for oy in range(ylo,yhi):
            l=max(da,float(oy));r=min(db,oy+1.)
            if r<=l:continue
            lo_y=sa+(l-da)*dyd;hi_y=sa+(r-da)*dyd
            lo_x=a+(l-da)*dxd;hi_x=a+(r-da)*dxd
            breaks=[l,r]
            # Source row tent changes and support boundaries.
            yy=ycenters[(ycenters>lo_y)&(ycenters<hi_y)]
            breaks.extend(da+(yy-sa)/dyd)
            # Source x tent boundaries and raster edges are all half
            # integers. Destination pixel x boundaries are integers.
            # Therefore every inverse edge/patch crossing occurs at
            # a half-integer horizontal shift, for every x simultaneously.
            if dxd:
                amin,amax=sorted([lo_x,hi_x])
                crossing=np.arange(np.floor(2*amin)+1,np.ceil(2*amax))*.5
                breaks.extend(da+(crossing-a)/dxd)
            cuts=np.unique(np.clip(breaks,l,r))
            for l0,r0 in zip(cuts[:-1],cuts[1:]):
                mid=(l0+r0)*.5;sy=sa+(mid-da)*dyd
                if sy<0. or sy>h:continue
                events+=1
                for f in GAUSS:
                    dy=l0+(r0-l0)*f
                    sy=sa+(dy-da)*dyd
                    shift=a+(dy-da)*dxd
                    iy0=int(np.floor(np.clip(sy-.5,0,h-1)));iy1=min(iy0+1,h-1)
                    v=np.clip(sy-.5,0,h-1)-iy0
                    bound=xedges+shift
                    horizontal=(1-v)*np.diff(antiderivative(iy0,bound),axis=0)+v*np.diff(antiderivative(iy1,bound),axis=0)
                    weight=(r0-l0)*.5
                    result[oy]+=weight*horizontal
                    coverage[oy]+=weight*np.diff(np.clip(bound,0,w))
    return result.astype(np.float32),coverage,events


def req(source,dest,scan,op,full=False):
    return dict(directory=str(source.parent),manifest_sha256=sha(source),dest_dir=str(dest),rate_num=RATE[0],rate_den=RATE[1],
                readout_seconds=dict(num=READOUT[0],den=READOUT[1]),reference_fraction=dict(num=REFERENCE[0],den=REFERENCE[1]),
                scan_direction=scan,operation=op,require_full_coverage=full,
                frames=[dict(source_frame=FIRST+i,velocity_px_per_second=v,acceleration_px_per_second2=a) for i,(v,a) in enumerate(MOTIONS)])


def centroid_error(img,x0,associated=False):
    # Independently measured actual bright line positions on decoded
    # raster output; use a wide local window and positive excess over
    # background. Evaluate only central rows with actual line support.
    rgb=img[:,:,0].astype(float) if associated else img[:,:,0].astype(float)*img[:,:,3]
    x=np.arange(W)+.5;y=np.arange(H);select=(x>x0-22)&(x<x0+22)
    a=np.maximum(rgb[:,select]-2.,0.)
    q=np.divide((a*x[select]).sum(axis=1),a.sum(axis=1),out=np.full(H,np.nan),where=a.sum(axis=1)>1.)
    ok=(y>=12)&(y<H-12)&np.isfinite(q)
    assert ok.sum()>=H-25
    return float(np.sqrt(np.mean((q[ok]-x0)**2))),float(np.max(np.abs(q[ok]-x0)))


def panel(out,ideal,rolling,native,stats):
    im=Image.new("RGB",(1000,570),"#101923");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=15)
    d.text((16,10),"KIMO / Calibrated rolling-scan plate correction and matchback",font=title,fill="#edf5fa")
    d.text((16,45),"Actual CC0 controlled line-scan derivatives; nonlinear projected motion, exact strip-area reconstruction.",font=body,fill="#b4cdda")
    for i in range(2):
        y=100+i*221
        for j,(label,img,assoc) in enumerate([("Controlled rolling observation",rolling[SCANS[0]][i],False),
            ("Native rectified plate",native[(SCANS[0],"rectify")][i],True),
            ("Native bottom-up matchback",native[(SCANS[1],"matchback")][i],True)]):
            x=16+j*329;d.text((x,y-22),label,font=body,fill="#e4f1f8")
            im.paste(preview(img,assoc).resize((316,190),Image.Resampling.NEAREST),(x,y))
    d.text((16,542),f"Measured straight-line RMS error: {stats['rolling_landmark_rms_px']:.3f}px before -> {stats['rectified_landmark_rms_px']:.3f}px after. Checker is display only.",font=body,fill="#b0e4d8")
    im.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir();ideal=fixture(stock)
    im,ideal,_=author(out/"ideal-source",list(ideal),first=FIRST);ideal=np.stack(ideal)
    rolling={};manifests={}
    for scan in SCANS:
        images=[rolling_samples(v,i,scan) for i,v in enumerate(ideal)]
        p,decoded,_=author(out/("rolling-"+scan),images,first=FIRST);rolling[scan]=np.stack(decoded);manifests[scan]=p
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    refusals={};rows=[];native={};native_receipts={}
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        baseline=req(manifests[SCANS[0]],out/"rectify-top_to_bottom",SCANS[0],"rectify")
        def reject(label,needle,arg):
            prior=c("get_project");dest=Path(arg["dest_dir"]);listing={p.name for p in out.iterdir()}
            old=sha(dest/"manifest.json") if dest.exists() else None
            try:c(TOOL,**arg)
            except KimoError as e:
                assert needle in str(e),(label,str(e));refusals[label]=str(e)
            else:raise AssertionError("unexpected success "+label)
            assert c("get_project")==prior and {p.name for p in out.iterdir()}==listing
            if old:assert sha(dest/"manifest.json")==old
        reject("manifest_hash","manifest SHA",dict(baseline,manifest_sha256="0"*64))
        reject("wrong_source_rate","rational source clock mismatch",dict(baseline,rate_num=24,rate_den=1))
        reject("nonreduced_readout","reduced exact rational",dict(baseline,readout_seconds={"num":2,"den":96}))
        reject("readout_longer_than_frame","no longer than one frame",dict(baseline,readout_seconds={"num":1,"den":20}))
        reject("bad_reference_fraction","reference fraction",dict(baseline,reference_fraction={"num":3,"den":2}))
        reject("invalid_scan","rolling scan request",dict(baseline,scan_direction="unknown"))
        reject("unknown_operation","rolling scan request",dict(baseline,operation="guess"))
        reject("missing_frame","frame count",dict(baseline,frames=baseline["frames"][:-1]))
        bad=copy.deepcopy(baseline);bad["frames"][-1]["source_frame"]=FIRST
        reject("repeated_frame_number","ordered source frame identity",bad)
        bad=copy.deepcopy(baseline);bad["frames"][-1]["velocity_px_per_second"]=[0.,10000.]
        reject("folded_scan","trajectory folds",bad)
        reject("required_full_support","full geometric coverage requested",dict(baseline,require_full_coverage=True))
        reject("required_full_matchback","full geometric coverage requested",req(im,out/"refused-full-matchback",SCANS[1],"matchback",True))
        source=manifests[SCANS[0]].parent/f"frame_{FIRST+N-1:08d}.exr";old=source.read_bytes();st=source.stat()
        decoy=rolling[SCANS[0]][-1].copy();decoy[10,10,0]+=.125
        try:
            sdk_write(source,decoy,FIRST+N-1);assert source.stat().st_size==st.st_size;os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
            reject("same_stat_source_decoy","reviewed SHA256",baseline)
        finally:
            source.write_bytes(old);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        bad=rolling[SCANS[0]].copy();bad[-1,12,12,3]=1.5
        m,_,_=author(out/"late-invalid-alpha",list(bad),first=FIRST)
        reject("late_invalid_alpha","alpha",req(m,out/"refused-alpha",SCANS[0],"rectify"))
        before=c("get_project")
        for scan in SCANS:
            for op in OPS:
                source=manifests[scan] if op=="rectify" else im
                args=req(source,out/f"{op}-{scan}",scan,op)
                reply=c(TOOL,**args);assert reply["published"] and before==c("get_project")
                _,actual=output_files(Path(args["dest_dir"]));native[scan,op]=actual;native_receipts[f"{scan}/{op}"]=reply
                assert reply["receipt"]["manifest_sha256"]==sha(Path(args["dest_dir"])/"manifest.json")
                for i,img in enumerate(actual):
                    source_img=rolling[scan][i] if op=="rectify" else ideal[i]
                    ref,geo,events=area_oracle(source_img,i,scan,op)
                    err=float(np.abs(img.astype(float)-ref).max())
                    row=reply["frame_metrics"][i]
                    assert err<2e-6,(scan,op,i,err)
                    assert abs(row["integrated_geometric_area"]-float(geo.sum()))<1e-7
                    assert row["max_independent_boundary_area_error"]<2e-9 and row["max_forward_inverse_roundtrip_px"]<2e-8
                    outside=geo==0.
                    assert np.all(img[outside].view("u4")==0)
                    assert row["full_geometry_pixels"]==int((np.abs(geo-1.)<=2e-9).sum())
                    q,y,s,t=knots(H,i,scan)
                    assert row["original_line_knots"]==H+2
                    for p in row["calibrated_line_landmarks"]:
                        idx=np.where(q==p["observed_row_y"])[0][0]
                        assert abs(p["relative_time_seconds"]-t[idx])<1e-14 and abs(p["ideal_row_y"]-y[idx])<1e-10 and abs(p["ideal_x_offset"]-s[idx])<1e-10
                    rows.append(dict(scan=scan,operation=op,words=int(ref.size),exact_words=int((img.view("u4")==ref.view("u4")).sum()),
                                     max_rgba_error=err,oracle_events=events,transparent_geometry_exterior=int(outside.sum()),**row))
        reject("existing_destination","already exists",baseline)
        # Neutral area profile is intentionally the same semantic operation
        # as W31 static area reconstruction, not original pixel identity.
        static=dict(directory=str(im.parent),manifest_sha256=sha(im),dest_dir=str(out/"static-area"),rate_num=RATE[0],rate_den=RATE[1],
                    output_width=W,output_height=H,columns=2,rows=2,frames=[dict(source_frame=FIRST+i,vertices=[[0,0],[W,0],[0,H],[W,H]]) for i in range(N)])
        sr=c("warp_verified_mesh_sequence",**static);assert sr["published"]
        _,static_img=output_files(out/"static-area")
        neutral=native[(SCANS[0],"matchback")][-1]
        assert np.array_equal(neutral.view("u4"),native[(SCANS[1],"matchback")][-1].view("u4"))
        neutral_static_error=float(np.abs(static_img[-1].astype(float)-neutral).max())
        neutral_static_exact=int((static_img[-1].view("u4")==neutral.view("u4")).sum())
        assert neutral_static_error<2e-6
        # Actual source landmark witness: observed rolling line visibly bent,
        # corrected native area image straight. Evaluation independent of
        # reported knot metrics and of the engine's boundary audit.
        e0=[];e1=[]
        for scan in SCANS:
            for i in range(2):
                for xc in (36,116):
                    e0.append(centroid_error(rolling[scan][i],xc,False)[0])
                    e1.append(centroid_error(native[(scan,"rectify")][i],xc,True)[0])
        assert max(e1)<.05 and min(e0)>2.
        # Ordinary associated EXR sequence ingest, verified source originals.
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1]);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        rr=native_receipts[f"{SCANS[0]}/rectify"]
        ing=c("ingest_verified_exr_sequence",directory=str(out/"rectify-top_to_bottom"),manifest_sha256=rr["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ing["frames"])==N and c("verify_original_media")["verified"]==N
    stats=dict(native_words=sum(r["words"] for r in rows),exact_words=sum(r["exact_words"] for r in rows),
               max_rgba_error=max(r["max_rgba_error"] for r in rows),max_native_boundary_closure=max(r["max_independent_boundary_area_error"] for r in rows),
               max_forward_inverse_roundtrip_px=max(r["max_forward_inverse_roundtrip_px"] for r in rows),
               rolling_landmark_rms_px=float(max(e0)),rectified_landmark_rms_px=float(max(e1)),
               zero_motion_static_area_words=int(static_img[-1].size),zero_motion_static_area_exact_words=neutral_static_exact,
               zero_motion_static_area_max_error=neutral_static_error,verified_ingest_frames=N,negative_requests=len(refusals))
    panel(out,ideal,rolling,native,stats)
    proof=dict(binary_sha256=sha(binary),sdk=OpenEXR.__version__,stock_provenance=PROVENANCE,stats=stats,rows=rows,
               native_receipts=native_receipts,refusals=refusals,files_sha256={str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("native_receipts","files_sha256")},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

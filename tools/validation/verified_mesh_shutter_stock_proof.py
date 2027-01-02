#!/usr/bin/env python3
"""SDK-decoded proof of native continuous translational exposures on CC0 stock.

Independent oracle: tent antiderivatives in *destination* coordinates, exact
event times and degree-four Gauss integration (not fixed temporal samples).
A separate small, genuinely nonseparable mesh uses moving vertex/edge crossing
events and direct inverse-affine spatial quadrature. No UI or audio.
"""
import argparse
import copy
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
import numpy as np
import OpenEXR
from PIL import Image, ImageDraw, ImageFont
from verified_mesh_warp_stock_proof import (
    BARY, RATE, PROVENANCE, area, author, box, clip_axis, member_image,
    output_files, preview, rect, sha, triangle_ids, sdk_write,
)

TOOL = "warp_verified_mesh_shutter_sequence"
STATIC = "warp_verified_mesh_sequence"
W, H, FIRST = 96, 64, 801
GAUSS = [(.5 - np.sqrt(3/5)/2, 5/18), (.5, 4/9), (.5 + np.sqrt(3/5)/2, 5/18)]


def mesh(x, y):
    return np.stack(np.meshgrid(x, y), axis=-1).reshape(-1, 2)


def fixtures(stock):
    # Actual two stocks, independent ffmpeg decode; deliberately signed,
    # super-white, and hand-authored partially transparent texture.
    tex = [np.ascontiguousarray(member_image(stock, i)[::2, ::2]) for i in range(3)]
    tex.append(tex[1].copy())
    dx = [np.array([3.75, 0.]), np.array([-2.375, 1.875]), np.zeros(2)]
    xs = [np.array([-2.125, 18.25, 52.75, 90.125]),
          np.array([3.125, 37.5, 62.25, 92.875]),
          np.array([4.25, 22.5, 68., 90.5])]
    ys = [np.array([5.25, 26.25, 58.125]),
          np.array([1.5, 32.75, 62.75]),
          np.array([4.875, 20.5, 54.125])]
    # Exposure reversal is physically identical, though texture and mesh may
    # change between other frames. Binary-exact authoring avoids point drift.
    xs.append(xs[1] + dx[1][0]); ys.append(ys[1] + dx[1][1]); dx.append(-dx[1])
    return tex, xs, ys, dx


def axis_model(n, axis):
    # Destination locations at which a center tent or an authored axis slope changes.
    g = np.linspace(0, n, len(axis))
    source = np.unique(np.r_[g, np.arange(n) + .5, 0., float(n)])
    z = np.interp(source, g, axis)
    a = np.maximum(0., 1. - np.abs(np.clip(source-.5, 0, n-1)[:, None] - np.arange(n)))
    width = np.diff(z)[:, None]
    prefix = np.vstack((np.zeros(n), np.cumsum((a[:-1] + a[1:]) * width/2, axis=0)))
    slope = np.diff(a, axis=0) / width
    def weights(edge):
        e = np.clip(edge, z[0], z[-1])
        j = np.searchsorted(z, e, side="right").clip(1, len(z)-1) - 1
        d = (e-z[j])[:, None]
        return np.diff(prefix[j] + a[j]*d + slope[j]*(.5*d*d), axis=0)
    return z, weights


def tensor_reference(tex, xg, yg, displacement):
    th, tw = tex.shape[:2]
    tx, wx = axis_model(tw, xg); ty, wy = axis_model(th, yg)
    tex = tex.astype(np.float64); tex[..., :3] *= tex[..., 3, None]
    x, y = np.arange(W+1), np.arange(H+1)
    sub = [0., 1.]
    for edge, knot, d in ((x, tx, displacement[0]), (y, ty, displacement[1])):
        if d:
            events = (edge[:, None] - knot)/d
            sub.extend(events[(events > 0.) & (events < 1.)])
    cuts = np.unique(sub)
    acc = np.zeros((H,W,4)); cov = np.zeros((H,W))
    for l, r in zip(cuts[:-1], cuts[1:]):
        for node, weight in GAUSS:
            t = l + (r-l)*node
            a = wy(y-t*displacement[1]); b = wx(x-t*displacement[0])
            # In a fixed combinatorial interval each integrated linear tent
            # is quadratic in time. Gauss3 integrates their product exactly.
            wt = weight*(r-l)
            intermediate = (a @ tex.reshape(th, -1)).reshape(H,tw,4)
            acc += wt*np.einsum("yic,xi->yxc", intermediate, b, optimize=True)
            cov += wt*(a.sum(axis=1)[:,None]*b.sum(axis=1))
    return acc.astype(np.float32), cov, len(cuts)-1


def cross(a, b):
    return a[0]*b[1] - a[1]*b[0]


def general_reference(tex, points, cols, rows, shift, w, h):
    """Piecewise motion of an already deformed triangle is integrated in TIME FIRST.

    For each fundamental triangle/texture piece and pixel, exactly split at
    moving vertex vs raster edge and fixed corner vs moving edge events. At fixed
    time use *direct inverse coordinates* and a positive degree-2 spatial
    quadrature rule, not duration times basis moments. This works with shear
    and nonshared axes; steps are determined by geometry rather than a tap count.
    """
    th, tw = tex.shape[:2]
    tex = tex.astype(np.float64); tex[..., :3] *= tex[..., 3, None]
    sp = mesh(np.linspace(0,tw,cols), np.linspace(0,th,rows))
    xx, yy = [np.r_[0., np.arange(n)+.5, float(n)] for n in (tw,th)]
    out = np.zeros((h,w,4)); count = 0
    for ids in triangle_ids(cols,rows):
        s = sp[ids]; dst = points[ids]
        transform = np.linalg.solve(np.c_[s, np.ones(3)], dst)
        inverse = np.linalg.solve(np.c_[dst, np.ones(3)], s)
        for j,(loy,hiy) in enumerate(zip(yy[:-1],yy[1:])):
            for i,(lox,hix) in enumerate(zip(xx[:-1],xx[1:])):
                p = list(map(tuple,s))
                for axis,lo,hi in [(0,lox,hix),(1,loy,hiy)]:
                    p=clip_axis(clip_axis(p,axis,lo,1),axis,hi,-1)
                if area(p)<1e-17: continue
                poly = np.c_[p,np.ones(len(p))] @ transform
                left,top,right,bottom = box(np.vstack([poly,poly+shift]), w,h)
                for y in range(top,bottom):
                    for x in range(left,right):
                        sub = [0.,1.]
                        for k,e in enumerate((x,y)):
                            if shift[k]:
                                for z in (e,e+1): sub.extend((z-poly[:,k])/shift[k])
                        for u,v in zip(poly,np.roll(poly,-1,axis=0)):
                            ed = v-u; det = cross(ed,shift)
                            if det:
                                for corner in ((x,y),(x+1,y),(x+1,y+1),(x,y+1)):
                                    sub.append(cross(ed,corner-u)/det)
                        cuts = np.unique(np.clip(sub,0.,1.))
                        for l,r in zip(cuts[:-1],cuts[1:]):
                            for node,weight in GAUSS:
                                t = l+(r-l)*node
                                shape = rect(list(map(tuple,poly+t*shift)),x,y)
                                for k in range(1,len(shape)-1):
                                    tri=np.array([shape[0],shape[k],shape[k+1]])
                                    z=abs(cross(tri[1]-tri[0],tri[2]-tri[0]))*.5
                                    if z<1e-20: continue
                                    sample=np.c_[BARY @ tri-t*shift,np.ones(3)] @ inverse
                                    coord=np.clip(sample-.5,[0.,0.],[tw-1,th-1])
                                    lower=coord.astype(int); upper=np.minimum(lower+1,[tw-1,th-1]); uv=coord-lower
                                    a,b=uv.T; i0,j0=lower.T; i1,j1=upper.T
                                    vals=(tex[j0,i0]*((1-a)*(1-b))[:,None]+tex[j0,i1]*(a*(1-b))[:,None]
                                          +tex[j1,i1]*(a*b)[:,None]+tex[j1,i0]*((1-a)*b)[:,None])
                                    out[y,x]+=z*weight*(r-l)*vals.mean(axis=0)
                                count+=1
    return out.astype(np.float32), count


def panel(out, imgs, static, actual):
    im=Image.new("RGB",(920,720),"#101923"); d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=24); body=ImageFont.load_default(size=15)
    d.text((16,10),"KIMO / Continuous shutter on a deformed plate",font=title,fill="#e4f3fa")
    d.text((16,47),"Two CC0 plates in scene-linear light. These are native SDK-decoded EXRs; checkerboard is display only.",font=body,fill="#aeccdc")
    for i in range(3):
        y=100+i*205
        for j,(label,img) in enumerate([("Reviewed texture",preview(imgs[i])),
                                        ("Native / shutter open",preview(static[i],True)),
                                        ("Native / full exposure",preview(actual[i],True))]):
            x=16+j*302; d.text((x,y-22),label,font=body,fill="#e4f3fa")
            im.paste(img.resize((288,176),Image.Resampling.NEAREST),(x,y))
    d.text((16,697),"Left to right: footage, deformed open grid, integrated translation. Third row is a zero-displacement control.",font=body,fill="#a9dbce")
    im.save(out/"comparison.png")


def points_frame(k,start,d):
    return {"source_frame":k,"vertices":start.tolist(),"shutter_displacement":d.tolist()}


def request(manifest,dest,cols,rows,w,h,frames):
    return dict(directory=str(manifest.parent),manifest_sha256=sha(manifest),dest_dir=str(dest),
                output_width=w,output_height=h,columns=cols,rows=rows,rate_num=RATE[0],rate_den=RATE[1],frames=frames)


def run(binary,stock,out):
    out.mkdir()
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    src,xs,ys,ds=fixtures(stock)
    m,src,md=author(out/"source",src,first=FIRST)
    frames=[points_frame(FIRST+i,mesh(x,y),d) for i,(x,y,d) in enumerate(zip(xs,ys,ds))]
    req=request(m,out/"swept",4,3,W,H,frames)
    refusals={};rows=[]
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def refuse(label,tt,arg,needle):
            before=c("get_project"); dest=Path(arg["dest_dir"])
            listing={p.name for p in dest.parent.iterdir()}
            existing=sha(dest/"manifest.json") if dest.exists() else None
            try:c(tt,**arg)
            except KimoError as e: assert needle in str(e),(label,str(e));refusals[label]=str(e)
            else:raise AssertionError("accepted "+label)
            assert c("get_project")==before
            assert {p.name for p in dest.parent.iterdir()}==listing
            if existing: assert sha(dest/"manifest.json")==existing
        for label,val,needle in [("missing",None,"explicit"),("null",None,"explicit"),("tiny",[1e-12,0],"1/4096"),
                                   ("beyond_extent",[2000,0],"extent"),("non_numeric",[0,"bad"],"explicit")]:
            bad=copy.deepcopy(req)
            if label=="missing": del bad["frames"][-1]["shutter_displacement"]
            else: bad["frames"][-1]["shutter_displacement"]=val
            refuse(label,TOOL,bad,needle)
        refuse("static_disallows_shutter",STATIC,req,"shutter_displacement")
        bad=copy.deepcopy(req);bad["frames"][2]["vertices"][5]=bad["frames"][2]["vertices"][0]
        refuse("fold",TOOL,bad,"touch or coincide")
        refuse("wrong_hash",TOOL,dict(req,manifest_sha256="0"*64),"manifest SHA")
        # A valid, equal-size SDK EXR with the same mtime is not the reviewed original.
        member=m.parent/md["frames"][-1]["file"]; stat=member.stat(); original=member.read_bytes()
        decoy=src[-1].copy();decoy[7,3,0]+=.125
        try:
            sdk_write(member,decoy,FIRST+len(src)-1)
            assert member.stat().st_size==stat.st_size
            os.utime(member,ns=(stat.st_atime_ns,stat.st_mtime_ns))
            refuse("same_stat_original_decoy",TOOL,req,"reviewed SHA256")
        finally:
            member.write_bytes(original);os.utime(member,ns=(stat.st_atime_ns,stat.st_mtime_ns))
        # The first member can render, but an inadmissible final member must
        # abandon staging, leave no partial destination and preserve the project.
        good=src[1][:3,:4].copy(); bad=good.copy();bad[2,2,3]=1.25
        bm,_,_=author(out/"invalid-late-source",[good,bad],first=951)
        bpoints=mesh([0.,4.],[0.,3.]);bd=np.array([.75,.5])
        late=request(bm,out/"late-refusal",2,2,7,5,[points_frame(951+i,bpoints,bd) for i in range(2)])
        refuse("late_nonphysical_alpha",TOOL,late,"alpha")
        before=c("get_project"); reply=c(TOOL,**req);assert c("get_project")==before
        assert reply["published"] and reply["profile"]=="reviewed_regular_uv_mesh_translational_box_shutter_v1"
        assert reply["receipt"]["manifest_sha256"]==sha(out/"swept"/"manifest.json")
        refuse("existing_destination",TOOL,req,"already exists")
        static_req=copy.deepcopy(req);static_req["dest_dir"]=str(out/"static")
        for f in static_req["frames"]:del f["shutter_displacement"]
        assert c(STATIC,**static_req)["published"]
        _,actual=output_files(out/"swept");_,baseline=output_files(out/"static")
        assert np.array_equal(actual[2].view("u4"),baseline[2].view("u4"))
        for i,metric in enumerate(reply["frame_metrics"]):
            ref,coverage,slabs=tensor_reference(src[i],xs[i],ys[i],ds[i])
            err=float(np.abs(actual[i].astype(float)-ref).max())
            assert err<2e-6, (i,err)
            outside=coverage==0
            assert np.all(actual[i][outside].view("u4")==0) and outside.any()
            assert metric["max_independent_boundary_area_error"]<2e-9 and abs(metric["integrated_geometric_area"]-coverage.sum())<1e-7
            if i==0:assert np.abs(actual[i,:,:,3]-coverage).max()<1e-7
            rows.append(dict(source_frame=FIRST+i,word_count=int(ref.size),exact_words=int((actual[i].view("u4")==ref.view("u4")).sum()),
                             max_abs_error=err,oracle_time_slabs=slabs,exact_exterior_pixels=int(outside.sum()),**{a:b for a,b in metric.items() if a!="source_frame"}))
        assert np.max(np.abs(actual[0]-baseline[0]))>.1
        assert np.min(actual[:,:,:,:3])<0. and np.max(actual[:,:,:,:3])>1.
        reverse_error=float(np.max(np.abs(actual[1].astype(float)-actual[3])));assert reverse_error<2e-6
        # Separately test a truly non-separable crooked grid, with native associated INPUT.
        crop=src[1][15:18,15:19].copy();crop[0,0]=[-.32,1.45,.7,.75]
        associated=crop.copy();associated[:,:,:3]*=associated[:,:,3,None]
        m2,_,_=author(out/"crooked-source",[associated],first=901,alpha_mode="associated")
        knots=np.array([[-.375,.5],[2.375,-.125],[5.5,.375],[-.0625,2.25],[2.625,1.4375],[5.1875,2.125],
                        [.25,4.5],[2.,3.875],[5.75,4.125]])
        shift=np.array([1.375,-.625])
        alt=request(m2,out/"crooked-swept",3,3,7,5,[points_frame(901,knots,shift)])
        assert c(TOOL,**alt)["published"];_,irregular=output_files(out/"crooked-swept")
        dec=associated.copy();dec[:,:,:3]=np.divide(associated[:,:,:3],associated[:,:,3,None],out=np.zeros_like(associated[:,:,:3]),where=associated[:,:,3,None]>0.)
        ref,neval=general_reference(dec,knots,3,3,shift,7,5)
        general_err=float(np.abs(irregular[0].astype(float)-ref).max());assert general_err<2e-6
        assert c("get_project")==before
        # Require an actual native verified import: each published file is reopened and pinned.
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1])
        c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,
                                            "tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ingested=c("ingest_verified_exr_sequence",directory=str(out/"swept"),manifest_sha256=reply["receipt"]["manifest_sha256"],track_id=track,record_start_frame=0)
        assert len(ingested["frames"])==len(actual) and c("verify_original_media")["verified"]==len(actual)
    panel(out,src,baseline,actual)
    proof={"binary_sha256":sha(binary),"sdk":OpenEXR.__version__,"stock_provenance":PROVENANCE,"native_receipt":reply,
           "rows":rows,"refusals":refusals,"verified_import_frames":len(actual),"zero_vs_static_words":int(actual[2].size),
           "reversed_exposure_max_abs_error":reverse_error,"nonseparable_max_abs_error":general_err,
           "nonseparable_oracle_gaussian_evaluations":neval,"nonseparable_words":int(ref.size),
           "nonseparable_exact_words":int((irregular[0].view("u4")==ref.view("u4")).sum()),
           "files_sha256":{str(f.relative_to(out)):sha(f) for f in out.rglob("*") if f.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("native_receipt","files_sha256")},indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):p.add_argument(n,type=Path)
    a=p.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

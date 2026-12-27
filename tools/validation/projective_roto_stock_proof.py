#!/usr/bin/env python3
"""Actual measured projective vector matte on authorized CC0 stock.

Usage: PYTHONPATH=<OpenEXR SDK+numpy> KIMO_THREADS=2 python3
       projective_roto_stock_proof.py <actual-W15-or-later-MCP> <prepared-stock> <out> [--compound] [--feather] [--shape-keys]
The input is the clean lossless RGB16 derivative of the previous controlled
denoising benchmark (not naturally noisy or measured scene radiance). This
short tracked island ROI is a planar local approximation, NOT ground-truth
track/segmentation. The independent dense math verifies the graph transports
the authored vector contour according to the ACTUAL fit supplied to it.
"""
import argparse,hashlib,json,os,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
W,H,FPS,N=320,180,25,7
ROI=[.24,.14,.86,.14,.86,.37,.24,.37]
# Explicit artist-style manual contour around the island in the first
# decoded frame. No automatic segmentation or claim of exact coastline.
ANCHORS=np.array([(94,58),(108,49),(123,47),(145,40),(163,38),(182,33),(198,37),
    (210,43),(226,48),(241,53),(264,58),(250,61),(223,62),(190,61),(160,61),(131,60),(108,60)],dtype=np.float64)
GAIN=np.array([1.30,1.15,.95],dtype=np.float64)
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def points():
    d=(np.roll(ANCHORS,-1,axis=0)-np.roll(ANCHORS,1,axis=0))*.14
    return [dict(x=x/W,y=y/H,ix=-dx/W,iy=-dy/H,ox=dx/W,oy=dy/H) for (x,y),(dx,dy) in zip(ANCHORS,d)]
def extra_contours():
    # Explicitly authored same-plane geometry, NOT independently tracked
    # objects or a semantic segmentation. A hole excludes a small central
    # region of the island and a separate small island emphasizes a second
    # ROI patch. Their actual rational projected area is verified below.
    def polygon(coords):return [{"x":x/W,"y":y/H} for x,y in coords]
    return [
        {"role":"hole","points":polygon([(155,44),(173,43),(178,51),(162,54)])},
        {"role":"island","points":polygon([(96,31),(112,29),(122,34),(107,39)])}
    ]
def projected_dense(v,h):
    # Independent ordinary reference cubic Bernstein evaluation, THEN H.
    h=np.asarray(h,dtype=np.float64);u=np.arange(512,dtype=np.float64)/512
    b=np.stack([(1-u)**3,3*(1-u)**2*u,3*(1-u)*u**2,u**3],axis=-1)
    poly=[]
    for i,a in enumerate(v):
        z=v[(i+1)%len(v)]
        c=np.array([[a["x"]*W,a["y"]*H],[(a["x"]+a.get("ox",0.))*W,(a["y"]+a.get("oy",0.))*H],
                    [(z["x"]+z.get("ix",0.))*W,(z["y"]+z.get("iy",0.))*H],[z["x"]*W,z["y"]*H]])
        q=b@c;hom=np.concatenate([q,np.ones((len(q),1))],axis=1)@h.T
        assert np.all(hom[:,2]*hom[0,2]>0)
        poly.append(hom[:,:2]/hom[:,2:])
    return np.concatenate(poly)
def clipped(poly,axis,limit,above):
    # Independent Sutherland-Hodgman convex half-plane clipping, vectorized
    # to avoid sharing the engine's edge/prefix integration arithmetic.
    if len(poly)==0:return poly
    prev=np.roll(poly,1,axis=0);keep=(poly[:,axis]>=limit) if above else (poly[:,axis]<=limit)
    prev_keep=np.roll(keep,1);change=keep!=prev_keep
    out=np.empty((2*len(poly),2));take=np.zeros(2*len(poly),bool)
    ix=np.flatnonzero(change);u=(limit-prev[ix,axis])/(poly[ix,axis]-prev[ix,axis])
    out[2*ix]=prev[ix]+u[:,None]*(poly[ix]-prev[ix]);take[2*ix]=True
    ix=np.flatnonzero(keep);out[2*ix+1]=poly[ix];take[2*ix+1]=True
    return out[take]
def dense_area(poly):
    prev=np.roll(poly,1,axis=0);result=np.zeros((H,W))
    # Exact binary interior/outside of the dense polygon away from edges.
    xc=np.arange(W)+.5
    for y in range(H):
        t=y+.5;hit=(prev[:,1]>t)!=(poly[:,1]>t)
        a=prev[hit];b=poly[hit]
        xs=a[:,0]+(b[:,0]-a[:,0])*(t-a[:,1])/(b[:,1]-a[:,1])
        result[y]=np.searchsorted(np.sort(xs),xc,side="right")%2
    # Independently clip every potentially intersected pixel, using every
    # dense segment's bounding cells, not pixels selected from engine output.
    cells=set()
    for a,b in zip(prev,poly):
        lo=np.floor(np.minimum(a,b)).astype(int);hi=np.floor(np.maximum(a,b)).astype(int)
        for y in range(max(0,lo[1]),min(H-1,hi[1])+1):
            for x in range(max(0,lo[0]),min(W-1,hi[0])+1):cells.add((x,y))
    for x,y in cells:
        q=clipped(clipped(clipped(clipped(poly,0,x,True),0,x+1,False),1,y,True),1,y+1,False)
        if len(q)<3:result[y,x]=0;continue
        q=q-[x,y];r=np.roll(q,1,axis=0)
        result[y,x]=abs(np.sum(q[:,0]*r[:,1]-q[:,1]*r[:,0]))*.5
    return result,len(cells)
def artist_refinement(vertices, kind):
    # Deliberate manual local changes, not estimated by the planar fit.
    # Different centers/scales mean the outer and hole are not carried by
    # one global transform. Transform handle *vectors* without translation.
    sx,sy,dx,dy,cx,cy={
        "outer":(1.008,1.12,-.15,-.4,180.,54.),
        "hole":(.87,.85,.8,.4,166.,49.),
        "island":(1.065,.95,-.5,.35,110.,34.)
    }[kind]
    out=[]
    for v in vertices:
        z=dict(v);z["x"]=((v["x"]*W-cx)*sx+cx+dx)/W;z["y"]=((v["y"]*H-cy)*sy+cy+dy)/H
        for key,scale in [("ix",sx),("ox",sx),("iy",sy),("oy",sy)]:
            if key in z:z[key]*=scale
        out.append(z)
    return out
def lerp_shape(a,b,t):
    return [{key:float(v+(z[key]-v)*t) for key,v in q.items()} for q,z in zip(a,b)]
def read_exr(path):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        v=np.stack([f.channels()[n].pixels for n in "RGBA"],axis=-1)
        assert v.shape==(H,W,4) and np.isfinite(v).all() and np.all(v[:,:,3]==1)
        return v
def visual(out,rows,compound=False):
    from PIL import Image,ImageDraw,ImageFont
    def display(v,gray=False):
        a=np.clip(v,0,1)
        if gray:a=np.repeat(a[:,:,None],3,axis=-1)
        else:a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(a*255)))
    im=Image.new("RGB",(1008,90+205*len(rows)),(16,21,31));d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=22);label=ImageFont.load_default(size=17)
    d.text((16,10),"KIMO / Measured compound roto: islands, exclusion hole, grade" if compound else "KIMO / Measured planar-vector roto and selective grading",font=title,fill=(232,242,252))
    for i,(frame,source,matte,grade) in enumerate(rows):
        y=76+205*i
        for j,(text,data,gray) in enumerate([("Actual source",source,False),("Compound matte: island & hole" if compound else "Tracked vector matte",matte,True),("Matte-driven island grade",grade,False)]):
            x=16+j*332
            if i==0:d.text((x,48),text,font=label,fill=(193,214,232))
            im.paste(display(data,gray),(x,y))
        d.text((16,y+181),f"Frame {frame} | same authored contour, actual measured fit",font=label,fill=(160,183,206))
    im.save(out/"comparison.png")
def run(binary,prepared,out,compound=False,feather=False,shape_keys=False):
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    info=json.loads((prepared/"prepared.json").read_text())
    source=prepared/"clean-rgb16.mkv";assert sha(source)==info["sha256"][source.name]
    out.mkdir(parents=True,exist_ok=True)
    if any(out.iterdir()):raise FileExistsError(out)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    times=[0,3,6] if shape_keys else [0,6];author=points();extras=extra_contours() if compound else []
    # The regenerated 7-frame stock derivative benefits from a larger
    # texture footprint. Back-check and robust influence are also tighter;
    # the actual held-out apply gate remains 0.25 px. This profile was
    # selected diagnostically on this plate, not an unseen tracking benchmark.
    tracker_profile=dict(max_features=100,min_distance=4,window=12,levels=2,fb_threshold_px=.12)
    fit_profile=dict(smooth=0,f_scale_px=.08,ransac_threshold_px=.15)
    with Kimo(exe=str(binary),timeout=120) as k:
        c=k.call;c("new_project",width=W,height=H,fps=FPS);c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
        a=c("import_media",path=str(source))["asset_id"];tr=c("add_track")["track_id"]
        clip=c("add_clip",track_id=tr,asset_id=a,source_type="media",start=0,duration=N/FPS,fit="stretch")["clip_id"]
        def render(kind):
            for frame in times:
                reply=c("render_float_exr",time=frame/FPS,path=str(out/f"{kind}-{frame}.exr"))
                assert not reply["output_transform_applied"]
        render("source")
        track=c("track_features",clip_id=clip,roi=ROI,start=0,end=N-1,**tracker_profile)
        assert track["source_binding"]["file_sha256"]==sha(source)
        fit=c("fit_track_homography",track_id=track["track_id"],corners=ROI,include_rows=True,**fit_profile)
        f=c("fit_info",fit_id=fit["fit_id"],frames=times)
        req=dict(fit_id=fit["fit_id"],target_clip_id=clip,output="matte",points=author,tolerance_px=.001,min_heldout=6,max_heldout_p95_px=.25,include_rows=True)
        if compound:req["contours"]=extras
        if feather:req["feather"]={"inner_px":3.,"outer_px":4.,"samples_per_axis":16}
        if shape_keys:
            refined=artist_refinement(author,"outer")
            refined_extras=[{"role":q["role"],"points":artist_refinement(q["points"],q["role"])} for q in extras]
            req["shape_keys"]=[{"t":5/FPS,"points":refined}]
            if extras:req["shape_keys"][0]["contours"]=refined_extras
        plan=c("apply_track_fit_matte",**req);assert plan["ready"],plan
        result=c("apply_track_fit_matte",**req,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"])
        assert result["applied"] and result["keys_written"]==N
        c("save_project",path=str(out/"roto-matte.kimo.json"));render("matte")
        if compound:
            assert plan["graph"]["nodes"][0]["params"]["contours"]==extras
            assert json.loads((out/"roto-matte.kimo.json").read_text())["kimo"]["schema_version"]==(19 if shape_keys else 18 if feather else 17)
        g=json.loads(json.dumps(plan["graph"]));g["nodes"].append({"id":"island-grade","type":"grade","inputs":{"source":"__frame__","mask":"tracked-roto"},"params":{"gain_rgb":GAIN.tolist()}});g["output"]="island-grade"
        c("add_vfx_graph",clip_id=clip,effect_id=result["effect_id"],graph=g,fade=0)
        c("save_project",path=str(out/"roto-grade.kimo.json"));render("grade")
    report={"binary":binary.name,"input_sha256":sha(source),"source_provenance":info["source_provenance"]["speedboat.webm"],"license":info["license"],
      "scope":"short real CC0 ROI, measured fit is not ground truth; manually authored " + ("same-plane island and hole contours (not independently tracked objects)" if compound else "contour") + ", not automatic segmentation",
      "compound":compound,"shape_keys":shape_keys,"feather":req.get("feather"),"additional_authored_contours":extras,
      "tracker_profile":tracker_profile,"fit_profile":fit_profile,
      "features":track["features"],"fit_summary":fit["summary"],"graph_plan_sha256":plan["plan_sha256"],"frames":{}}
    rows=[]
    for frame,hdata in zip(times,f["frames_data"]):
        assert hdata["rel_frame"]==frame
        src=read_exr(out/f"source-{frame}.exr")[:,:,:3].astype(np.float64)
        m=read_exr(out/f"matte-{frame}.exr");grade=read_exr(out/f"grade-{frame}.exr")[:,:,:3].astype(np.float64)
        assert np.all(m[:,:,0]==m[:,:,1]) and np.all(m[:,:,1]==m[:,:,2])
        actual=m[:,:,0].astype(np.float64)
        at_author,at_extras=author,extras
        if shape_keys:
            u=min(1.,frame/5.)
            at_author=lerp_shape(author,refined,u)
            at_extras=[{"role":q["role"],"points":lerp_shape(q["points"],z["points"],u)} for q,z in zip(extras,refined_extras)]
        if feather:
            from roto_feather_oracle import selected_cells,pixel_oracle
            polygons=[projected_dense(v,hdata["H_px"]) for v in [at_author]+[contour["points"] for contour in at_extras]]
            cells=selected_cells(polygons,W,H)
            truth=pixel_oracle(polygons,cells)
            err=float(max(abs(actual[y,x]-t) for (x,y),t in zip(cells,truth)))
            n=len(cells)
            assert err<.002,(frame,err)
        else:
            oracle,n= dense_area(projected_dense(at_author,hdata["H_px"]))
            if compound:
                # Independently clip every authored path in its actual projected
                # destination. Sum signed polygon-cell areas, never multiply
                # the independently antialiased masks. Bounds ensure the chosen
                # authored region topology is valid before comparing to Kimo.
                for contour in at_extras:
                    area,m=dense_area(projected_dense(contour["points"],hdata["H_px"]))
                    oracle+=area*(-1 if contour["role"]=="hole" else 1);n+=m
                assert oracle.min()>-1e-8 and oracle.max()<1+1e-8
            err=float(np.max(np.abs(actual-oracle)));assert err<.005,(frame,err)
        color_truth=src*(1+actual[:,:,None]*(GAIN-1))
        grade_err=float(np.max(np.abs(grade-color_truth)));assert grade_err<3e-6,(frame,grade_err)
        assert np.array_equal(grade[actual==0],src[actual==0])
        report["frames"][str(frame)]={"pixels":W*H,"independent_edge_cells":n,
              "oracle":"64x64 cell quadrature over dense reference Beziers at geometry-selected pixels" if feather else "independent dense clipping","matte_max_abs_error_vs_dense_fit":err,
              "grade_max_abs_error_vs_masked_gain":grade_err,"fractional_pixels":int(((actual>0)&(actual<1)).sum()),
              "outside_mask_unchanged_pixels":int((actual==0).sum())}
        rows.append((frame,src,actual,grade))
    visual(out,rows,compound)
    (out/"fit-and-plan.json").write_text(json.dumps({"track":track,"fit":fit,"H":f,"plan":plan},indent=2)+"\n")
    report["files_sha256"]={n.name:sha(n) for n in out.iterdir()}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("prepared",type=Path);p.add_argument("out",type=Path)
    p.add_argument("--compound",action="store_true")
    p.add_argument("--feather",action="store_true",help="Use recovered schema18 compact-support feather; verify with independent distance oracle.")
    p.add_argument("--shape-keys",action="store_true",help="Exercise base, interpolated and held artist shape corrections under the measured plane.")
    a=p.parse_args();run(a.binary.resolve(),a.prepared.resolve(),a.out.resolve(),a.compound,a.feather,a.shape_keys)

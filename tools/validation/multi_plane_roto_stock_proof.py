#!/usr/bin/env python3
"""Independent actual-stock plane tracking and hard Boolean geometric roto.

Two deliberately authored independent native motions with real CC0 stock
textures, visibility masks, and known translated polygon geometry. Native
masked LK fits, actual one-transaction multi-plane roto bake and full FLOAT
coverage/grade tests. This is not a claim of natural motion inference or
physical captured geometry. Use --prepare-tracks-only with a pre-W25 engine
to independently audit the stock tracking fixture before the new node exists.
"""
import argparse,copy,hashlib,json,os,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from planar_donor_stock_proof import W,H,FPS,ffmpeg,encode,setup,sha,mask,translate
from verified_lens_stock_proof import read_rgba
from multi_backing_stock_proof import PROVENANCE

SHIFTS_BG=[(0,0),(1,1),(2,1),(3,2)]
SHIFTS_FG=[(0,0),(-2,1),(-3,2),(-4,3)]
FX0,FX1,FY0,FY1=100,260,42,160
ROIS={"screen":[20,18,300,166],"occluder":[FX0+5,FY0+5,FX1-5,FY1-5]}
SHAPES={"screen":[[45.25,29.5],[167.75,29.5],[167.75,151.25],[45.25,151.25]],"occluder":[[137.25,57.75],[216.5,57.75],[216.5,132.5],[137.25,132.5]]}
STRICT=.25


def stock_rgb(path):
    p=PROVENANCE[path.name];assert sha(path)==p["sha256"] and hashlib.sha1(path.read_bytes()).hexdigest()==p["sha1"]
    payload=ffmpeg(["-threads","1","-i",path,"-vf",f"scale={W}:{H}:force_original_aspect_ratio=increase:flags=lanczos,crop={W}:{H}","-frames:v","1","-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
    return np.frombuffer(payload,dtype="<u2").reshape(H,W,3).copy()


def prepare(stock,out):
    out.mkdir(parents=True,exist_ok=False);background=stock_rgb(stock/"speedboat.webm");foreground=stock_rgb(stock/"mthood.webm")
    # A measured background is visible except the independently translated
    # foreground panel. Each visibility mask excludes the other plane and
    # allows a conservative margin around different motion at the edges.
    patch=foreground[FY0:FY1,FX0:FX1].copy();frames=[];masks={"screen":[],"occluder":[]}
    yy,xx=np.mgrid[:H,:W]
    for i,((bx,by),(fx,fy)) in enumerate(zip(SHIFTS_BG,SHIFTS_FG)):
        frame=translate(background,bx,by,0);frame[FY0+fy:FY1+fy,FX0+fx:FX1+fx]=patch;frames.append(frame)
        bg=translate(np.ones((H,W),bool),bx,by,False);bg[FY0+fy-2:FY1+fy+2,FX0+fx-2:FX1+fx+2]=False
        fg=np.zeros((H,W),bool);fg[FY0+fy+2:FY1+fy-2,FX0+fx+2:FX1+fx-2]=True
        masks["screen"].append({"frame":i,"visibility":mask(out/f"screen-visible-{i}.kimopx",bg)});masks["occluder"].append({"frame":i,"visibility":mask(out/f"occluder-visible-{i}.kimopx",fg)})
    path=out/"controlled-planar-stock.mkv";encode(path,frames)
    (out/"prepared.json").write_text(json.dumps({"source_sha256":sha(path),"provenance":PROVENANCE,"scope":"Actual stock RGB textures; two independently authored image-plane translations and explicit visibility masks; not naturally captured independent scene motion.","masks":masks,"bg_shifts":SHIFTS_BG,"fg_shifts":SHIFTS_FG},indent=2)+"\n")
    return path,masks


def roi(name):
    x0,y0,x1,y1=ROIS[name];return [x0/W,y0/H,x1/W,y0/H,x1/W,y1/H,x0/W,y1/H]


def apply_h(Hm,points):
    a=np.column_stack([np.array(points,dtype=np.float64),np.ones(len(points))])@np.array(Hm,dtype=np.float64).T
    return a[:,:2]/a[:,2,None]


def track(c,path,masks):
    clip=setup(c,path,4);asset=next(iter(c("get_project")["assets"]));c("pin_original_media",asset_ids=[asset])
    tracks={};fits={};known={}
    for name,shifts in [("screen",SHIFTS_BG),("occluder",SHIFTS_FG)]:
        tr=c("track_features_masked",clip_id=clip,expect_source_sha256=sha(path),start=0,end=3,roi=roi(name),masks=masks[name],max_features=240,min_distance=4.,window=5,levels=2,fb_threshold_px=.12,holdout_every=4,
             min_train=12,min_heldout=6,min_train_hull_fraction=.05,min_heldout_hull_fraction=.03,max_heldout_p95_px=STRICT)
        assert tr["visibility"]["ready_for_fit"],(name,tr)
        fit=c("fit_track_homography",track_id=tr["track_id"],corners=roi(name),smooth=0,f_scale_px=.05,ransac_threshold_px=.10,min_train=12,max_nfev=150)
        assert fit["summary"]["fit_worst_frame_p95_px"]<=STRICT,(name,fit)
        info=c("fit_info",fit_id=fit["fit_id"],frames=[0,1,2,3]);tracks[name]=tr;fits[name]={"fit":fit,"info":info}
        # fit_info returns explicit pixel-domain homographies per frame.
        rows=info.get("frames_data",info.get("rows"))
        if rows is None:raise AssertionError((name,"fit_info shape",info.keys()))
        points=np.array(SHAPES[name]);mats=[];errors=[]
        for j,row in enumerate(rows):
            h=row.get("H_px");assert h is not None,row
            h=np.asarray(h).reshape(3,3);mats.append(h.tolist());mapped=apply_h(h,points)
            errors.append(float(np.max(np.linalg.norm(mapped-(points+np.asarray(shifts[j])),axis=1))))
        assert max(errors)<.10,(name,errors)
        known[name]={"max_known_shape_error_px":max(errors),"per_frame":errors,"H":mats,"heldout_p95":fit["summary"]["fit_worst_frame_p95_px"]}
    return clip,asset,tracks,fits,known


def request(clip,path,fits,expression=None,output="matte"):
    planes=[{"id":name,"fit_id":fits[name]["fit"]["fit_id"],"points":[{"x":x/W,"y":y/H} for x,y in SHAPES[name]],"tolerance_px":.001} for name in ("screen","occluder")]
    return {"target_clip_id":clip,"expect_source_sha256":sha(path),"planes":planes,"expression":expression or {"op":"subtract","args":["screen","occluder"]},"output":output,"min_heldout":6,"max_heldout_p95_px":STRICT,"include_rows":True}


GAIN=np.array([1.65,.83,.79],np.float64)


def render(c,dest):
    reply=c("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=0,frame_count=4,alpha_mode="associated")
    manifest=dest/"manifest.json";assert reply["manifest_sha256"]==sha(manifest) and reply["transparent_canvas"]
    images=[]
    for r in json.loads(manifest.read_text())["frames"]:
        path=dest/r["file"];assert sha(path)==r["sha256"]
        images.append(read_rgba(path))
    return np.array(images)


def clip_poly(subject,clipper):
    # Independent Sutherland-Hodgman convex clipping, not the engine's
    # vertical slab sweep, interval integration, or raster-alpha arithmetic.
    a=np.asarray(subject,dtype=np.float64)
    for j,u in enumerate(clipper):
        if not len(a):break
        edge=clipper[(j+1)%len(clipper)]-u;out=[]
        for k,x in enumerate(a):
            y=a[(k+1)%len(a)];dx=edge[0]*(x[1]-u[1])-edge[1]*(x[0]-u[0]);dy=edge[0]*(y[1]-u[1])-edge[1]*(y[0]-u[0])
            if dx>=0:out.append(x)
            if (dx>=0)!=(dy>=0):out.append(x+(y-x)*(dx/(dx-dy)))
        a=np.asarray(out,dtype=np.float64).reshape(-1,2)
    return a


def polygon_area(a):
    if len(a)<3:return 0.
    # Shift the origin to this pixel/local polygon, reducing cancellation.
    z=a-a[0];return abs(float(np.sum(z[:,0]*np.roll(z[:,1],-1)-z[:,1]*np.roll(z[:,0],-1))))*.5


def polygon_coverage(poly):
    poly=np.asarray(poly,dtype=np.float64);out=np.zeros((H,W),np.float64)
    if len(poly)<3:return out
    yy,xx=np.mgrid[:H,:W];x=xx+.5;y=yy+.5;inside=np.ones((H,W),bool);outside=np.zeros((H,W),bool)
    for j,u in enumerate(poly):
        e=poly[(j+1)%len(poly)]-u
        if abs(e).sum()<1e-13:continue
        q=e[0]*(y-u[1])-e[1]*(x-u[0]);d=.5*(abs(e[0])+abs(e[1]))
        inside&=q>=d;outside|=q<=-d
    out[inside]=1.
    for y,x in zip(*np.where(~inside&~outside)):
        cell=np.array([[x,y],[x+1.,y],[x+1.,y+1.],[x,y+1.]])
        out[y,x]=polygon_area(clip_poly(poly,cell))
    return np.clip(out,0,1)


def boolean_cov(a,b,op):
    ca=polygon_coverage(a);cb=polygon_coverage(b);ci=polygon_coverage(clip_poly(a,b))
    return {"union":ca+cb-ci,"intersect":ci,"subtract":ca-ci,"xor":ca+cb-2*ci}[op]


def ellipse_points(shift=(0.,0.)):
    # Four true cubic arcs of an explicitly authored convex ellipse; the
    # actual polynomial (not an ideal circle) is the independent oracle.
    cx,cy=175.+shift[0],96.+shift[1];rx,ry=38.,38.;k=4*(np.sqrt(2)-1)/3
    return [{"x":(cx+rx)/W,"y":cy/H,"ix":0.,"iy":-k*ry/H,"ox":0.,"oy":k*ry/H},
            {"x":cx/W,"y":(cy+ry)/H,"ix":k*rx/W,"iy":0.,"ox":-k*rx/W,"oy":0.},
            {"x":(cx-rx)/W,"y":cy/H,"ix":0.,"iy":k*ry/H,"ox":0.,"oy":-k*ry/H},
            {"x":cx/W,"y":(cy-ry)/H,"ix":-k*rx/W,"iy":0.,"ox":k*rx/W,"oy":0.}]


def dense_bezier(points):
    u=np.linspace(0,1,256,endpoint=False);out=[]
    for i,a in enumerate(points):
        b=points[(i+1)%len(points)];p=np.array([[a["x"],a["y"]],[a["x"]+a.get("ox",0.),a["y"]+a.get("oy",0.)],[b["x"]+b.get("ix",0.),b["y"]+b.get("iy",0.)],[b["x"],b["y"]]])*np.array([W,H])
        q=(1-u[:,None])**3*p[0]+3*(1-u[:,None])**2*u[:,None]*p[1]+3*(1-u[:,None])*u[:,None]**2*p[2]+u[:,None]**3*p[3];out.extend(q)
    return np.asarray(out)


def independent(known,op,curved=False):
    out=[];truth_motion=[];polys=[]
    for i in range(4):
        a=np.asarray(SHAPES["screen"]);b=dense_bezier(ellipse_points((1.5*min(1,i/2),-.75*min(1,i/2)))) if curved else np.asarray(SHAPES["occluder"])
        am=apply_h(known["screen"]["H"][i],a);bm=apply_h(known["occluder"]["H"][i],b)
        out.append(boolean_cov(am,bm,op));truth_motion.append(boolean_cov(a+SHIFTS_BG[i],b+SHIFTS_FG[i],op));polys.append((am,bm))
    return np.array(out),np.array(truth_motion),polys


def display(rgb):
    a=np.clip(rgb[:,:,:3],0,1);a=np.where(a<=.0031308,12.92*a,1.055*np.power(a,1/2.4)-.055)
    return Image.fromarray(np.uint8(np.rint(a*255)))


def panel(out,sources,matte,grade,polys,stats):
    im=Image.new("RGB",(1032,516),(14,22,31));d=ImageDraw.Draw(im);title=ImageFont.load_default(size=22);text=ImageFont.load_default(size=14);sub=ImageFont.load_default(size=16)
    d.text((16,10),"KIMO / Independently tracked multi-plane hard Boolean roto",font=title,fill="#edf5fa")
    d.text((16,40),"Actual CC0 textures; controlled independent motion and authored paths. Cyan screen minus gold occluder.",font=text,fill="#b7ccdc")
    for j,i in enumerate((0,3)):
        y=87+211*j
        for c,name,img in [(0,f"Native source {i} / projected paths",sources[i]),(1,f"Joint matte {i} / pre-raster subtract",matte[i]),(2,f"Native masked grade {i}",grade[i])]:
            x=16+c*336;d.text((x,y-22),name,font=sub,fill="#e2eef4");p=display(img) if c!=1 else Image.fromarray(np.uint8(np.rint(np.clip(img[:,:,:3],0,1)*255)))
            if c==0:
                pd=ImageDraw.Draw(p);a,b=polys[i];pd.line([tuple(v) for v in np.vstack([a,a[:1]])],fill="#43d7ed",width=2);pd.line([tuple(v) for v in np.vstack([b,b[:1]])],fill="#ffcf67",width=2)
            im.paste(p,(x,y))
    d.text((16,494),f"Hard four-op mask error {stats['hard_max_fit_geometry_error']:.3g} | Curved measured oracle {stats['curved_max_fit_geometry_error']:.3g} | Grade outside exact ≥ {min(stats['outside_unchanged_pixels']):,} px/frame",font=text,fill="#a3e4d6")
    im.save(out/"comparison.png")


def run(binary,stock,out,tracks_only=False):
    path,masks=prepare(stock,out);sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"));from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";refusals={};plans={};actual={};stats={}
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip,asset,tracks,fits,known=track(c,path,masks)
        evidence={"binary_sha256":sha(binary),"source_sha256":sha(path),"tracks":tracks,"fits":fits,"known":known}
        (out/"tracking-proof.json").write_text(json.dumps(evidence,indent=2)+"\n")
        if tracks_only:print(json.dumps({"known":known},indent=2));return
        sources=render(c,out/"source-native")
        raw=ffmpeg(["-threads","1","-i",path,"-f","rawvideo","-pix_fmt","rgb48le","pipe:1"])
        rgb=np.frombuffer(raw,dtype="<u2").reshape(4,H,W,3);srcerr=float(np.max(np.abs(sources[:,:,:,:3].astype(np.float64)-rgb.astype(np.float64)/65535.)));assert srcerr<1e-6 and np.all(sources[:,:,:,3]==1.)
        def reject(label,needle,tool,**args):
            before=c("get_project")
            try:c(tool,**args)
            except KimoError as e:assert needle in str(e),(label,str(e));assert before==c("get_project"),label;refusals[label]=str(e)
            else:raise AssertionError(label)
        base=request(clip,path,fits)
        dup=copy.deepcopy(base);dup["planes"][1]["fit_id"]=dup["planes"][0]["fit_id"];reject("repeated_fit","distinct","apply_track_fit_roto_set",**dup)
        bad=copy.deepcopy(base);bad["expect_source_sha256"]="0"*64;reject("bad_source_pin_hash","SHA256 pin","apply_track_fit_roto_set",**bad)
        # Mutate only a generated controlled mask copy before rehearsal,
        # proving exact reviewed mask bytes are actually rechecked; restore.
        maskfile=Path(masks["occluder"][1]["visibility"]["path"]);b=maskfile.read_bytes();bad=bytearray(b);bad[-1]^=1;maskfile.write_bytes(bad)
        try:reject("stale_visibility_mask","stale or invalid","apply_track_fit_roto_set",**base)
        finally:maskfile.write_bytes(b)
        assert sha(maskfile)==masks["occluder"][1]["visibility"]["sha256"]
        effect=None
        for op in ("union","intersect","xor","subtract"):
            if effect is not None:c("remove_effect",clip_id=clip,effect_id=effect)
            req=request(clip,path,fits,{"op":op,"args":["screen","occluder"]});before=c("get_project");plan=c("apply_track_fit_roto_set",**req);assert plan["ready"] and plan["measured_geometry_frames"]==4 and before==c("get_project")
            if op=="union":
                reject("stale_graph_plan","plan_drift","apply_track_fit_roto_set",**dict(req,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256="0"*64))
            applied=c("apply_track_fit_roto_set",**dict(req,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]));effect=applied["effect_id"];assert applied["applied"]
            plans[op]=plan;f=actual[op]=render(c,out/f"matte-{op}")
            if op=="union":
                c("undo");again=render(c,out/"undo-raw-source");assert np.array_equal(again.view(np.uint32),sources.view(np.uint32));c("redo");again=render(c,out/"redo-joint-union");assert np.array_equal(again.view(np.uint32),f.view(np.uint32))
        reject("unpin_bound_source","SHA256 pin","unpin_original_media",asset_ids=[asset])
        bad=copy.deepcopy(plans["subtract"]["graph"]);bad["nodes"][0]["params"]["planes"][0]["shape"]["keys"][1]["quad"][0][0]+=.001
        reject("tampered_measured_quad","measured quad hash","add_vfx_graph",clip_id=clip,effect_id=effect,graph=bad)
        # A shape-only edit remains editable; the independent measured quad
        # hash and source-clock contract are unchanged. Build a convex curved
        # contour and artist refinement as a new reviewed fit authoring.
        c("remove_effect",clip_id=clip,effect_id=effect)
        req=request(clip,path,fits);req["planes"][1]["points"]=ellipse_points();req["planes"][1]["shape_keys"]=[{"t":2/FPS,"points":ellipse_points((1.5,-.75))}]
        plan=c("apply_track_fit_roto_set",**req);assert plan["ready"];applied=c("apply_track_fit_roto_set",**dict(req,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]));effect=applied["effect_id"];plans["curved"]=plan;actual["curved"]=render(c,out/"matte-curved")
        graph=copy.deepcopy(plan["graph"]);graph["nodes"].append({"id":"warm-grade","type":"grade","inputs":{"source":"__frame__","mask":"joint-roto"},"params":{"gain_rgb":GAIN.tolist()}});graph["output"]="warm-grade"
        c("add_vfx_graph",clip_id=clip,effect_id=effect,graph=graph,fade=0);grade=render(c,out/"grade-curved")
        project=out/"joint-grade.kimo.json";c("save_project",path=str(project));p=json.loads(project.read_text());assert p["kimo"]["schema_version"]==23
        p["kimo"]["schema_version"]=22;old=out/"downgraded.kimo.json";old.write_text(json.dumps(p));reject("schema_downgrade","schema_version 23","load_project",path=str(old))
    with Kimo(exe=str(binary),timeout=180) as k:
        k.call("load_project",path=str(project));reload=render(k.call,out/"reloaded-grade");assert np.array_equal(grade.view(np.uint32),reload.view(np.uint32))
    stats={"source_rgb_max_error":srcerr,"hard":{},"curved":{},"outside_unchanged_pixels":[]}
    for op in ("union","intersect","xor","subtract","curved"):
        curves=op=="curved";ref,known_truth,polys=independent(known,"subtract" if curves else op,curves);f=actual[op]
        assert np.all(f[:,:,:,3]==1) and np.array_equal(f[:,:,:,0],f[:,:,:,1]) and np.array_equal(f[:,:,:,1],f[:,:,:,2]);a=f[:,:,:,0].astype(np.float64)
        delta=float(np.max(np.abs(a-ref)));motion=float(np.max(np.abs(a-known_truth)));assert delta<(.002 if curves else 2e-6),(op,delta);assert motion<.02,(op,motion)
        outstat={"complete_pixels":4*W*H,"max_fit_geometry_area_error":delta,"max_known_motion_area_error":motion,"fractional_pixels_per_frame":[int(((p>0)&(p<1)).sum()) for p in a]}
        if curves:stats["curved"]=outstat;curved_polys=polys;curved_actual=a
        else:stats["hard"][op]=outstat
    stats["hard_max_fit_geometry_error"]=max(v["max_fit_geometry_area_error"] for v in stats["hard"].values());stats["curved_max_fit_geometry_error"]=stats["curved"]["max_fit_geometry_area_error"]
    truth_rgb=sources[:,:,:,:3].astype(np.float64)*(1+curved_actual[:,:,:,None]*(GAIN-1));stats["grade_max_rgb_error"]=float(np.max(np.abs(grade[:,:,:,:3].astype(np.float64)-truth_rgb)));assert stats["grade_max_rgb_error"]<3e-6
    for i in range(4):
        outside=curved_actual[i]==0;assert np.array_equal(grade[i][outside].view(np.uint32),sources[i][outside].view(np.uint32));stats["outside_unchanged_pixels"].append(int(outside.sum()))
    panel(out,sources,actual["curved"],grade,curved_polys,stats)
    proof={**evidence,"scope":"Real licensed CC0 stock textures in a controlled independently translated two-plane plate, explicit visibility masks and artist paths; actual native masked fits, joint measured curve/polygon coverage and independent geometric oracle. Not natural scene geometry or universal tracking accuracy.","plans":plans,"stats":stats,"refusals":refusals,"undo_redo_and_independent_session_reload_pixels_exact":True,"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({"stats":stats,"refusals":refusals,"known":known,"panel_sha256":sha(out/"comparison.png")},indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("stock",type=Path);a.add_argument("out",type=Path);a.add_argument("--prepare-tracks-only",action="store_true");p=a.parse_args();run(p.binary.resolve(),p.stock.resolve(),p.out.resolve(),p.prepare_tracks_only)

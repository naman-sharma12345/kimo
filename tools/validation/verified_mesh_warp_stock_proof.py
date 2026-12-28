#!/usr/bin/env python3
"""Native reviewed deforming mesh warp, independent destination-first oracle.

Actual CC0 stock pixels are independently decoded into reviewed FLOAT32
scene-linear textures. All mesh deformation is explicitly authored; no
motion tracker or physical geometry inference is claimed. Independent
oracle clips destination triangles to pixels *first*, then cuts those
polygons by inverse affine sample-center patch halfplanes, and evaluates
global UV at a positive symmetric three-point degree-two triangle rule.
An independent signed exterior-fan clipping audit verifies seam coverage.
"""
import argparse
import copy
import hashlib
import json
import os
import shutil
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import OpenEXR as exr
from tracked_plate_insert_sequence_stock_proof import sdk_write,sdk_read,RATE
from tracked_plate_insert_stock_proof import clip_axis,area
from planar_donor_stock_proof import ffmpeg,sha,hash_bytes
from multi_backing_stock_proof import PROVENANCE
from multi_plane_roto_stock_proof import render,display

TW,TH=112,80
W,H=320,180
COLS,ROWS=7,5
FIRST=301
BARY=np.array([[2/3,1/6,1/6],[1/6,2/3,1/6],[1/6,1/6,2/3]],np.float64)


def authored_grid(frame,w=W,h=H,cols=COLS,rows=ROWS):
    u,v=np.meshgrid(np.linspace(0,1,cols),np.linspace(0,1,rows))
    phase=.75*frame
    xxx=30+254*u+15*(v-.5)*np.sin(2*np.pi*u+phase)+7*np.sin(np.pi*v)*np.sin(np.pi*u+phase)
    yyy=33+111*v+12*np.sin(2*np.pi*u+phase)*(.75+.25*v)+7*np.sin(np.pi*v)*np.cos(2*np.pi*u-phase)
    # Last frame also tests a genuine off-canvas crop and moving silhouette.
    if frame==3:xxx-=36;yyy+=12
    return np.stack([xxx*w/W,yyy*h/H],axis=-1).reshape(-1,2)


def member_image(stock,i):
    name="speedboat.webm" if i%2==0 else "mthood.webm"
    path=stock/name;p=PROVENANCE[name]
    assert sha(path)==p["sha256"] and hashlib.sha1(path.read_bytes()).hexdigest()==p["sha1"]
    raw=ffmpeg(["-threads","1","-ss",.7+i*.5,"-i",path,"-vf",f"scale={TW}:{TH}:force_original_aspect_ratio=increase:flags=lanczos,crop={TW}:{TH}",
                "-frames:v","1","-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
    rgb=np.frombuffer(raw,"<u2").reshape(TH,TW,3).astype(np.float64)/65535.
    rgb=np.where(rgb<.081,rgb/4.5,((rgb+.099)/1.099)**(1/.45))*1.15
    label=Image.new("L",(TW,TH));d=ImageDraw.Draw(label)
    d.text((8,12),"KIMO",font=ImageFont.load_default(size=22),fill=255)
    d.text((10,36),"DEFORM",font=ImageFont.load_default(size=12),fill=220)
    a=np.asarray(label,np.float64)/255.
    rgb=rgb*(1-a[:,:,None])+np.array([2.15,1.05,.9])*a[:,:,None]
    y,x=np.mgrid[:TH,:TW]
    rgb[(y>=60)&(y<64),1]=-.31-.05*i
    alpha=np.ones((TH,TW),np.float64) if i==0 else np.clip(.43+.72*x/(TW-1)+.18*np.sin(y*.09+i),0,1)
    if i:
        alpha[(y<13)&(x>84)]=0.;rgb[alpha==0]=[200.,-170.,150.]
    return np.dstack([rgb,alpha]).astype(np.float32)


def author(folder,images,first=FIRST,alpha_mode="straight"):
    folder.mkdir();rows=[];decoded=[]
    for i,img in enumerate(images):
        frame=first+i;path=folder/f"frame_{frame:08d}.exr"
        sdk_write(path,img,frame,tag=alpha_mode)
        src,h=sdk_read(path)
        assert np.array_equal(src.view("u4"),img.view("u4"))
        assert h["kimoPlateFrame"]==frame and h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1]
        decoded.append(src)
        rows.append({"frame":frame,"file":path.name,"bytes":path.stat().st_size,"sha256":sha(path)})
    h,w=images[0].shape[:2]
    m={"schema":"kimo.verified-exr-sequence.1","width":w,"height":h,"first_frame":first,
       "rate":{"num":RATE[0],"den":RATE[1]},"transfer":"scene_linear","gamut":0,"reference_white_nits":100.,
       "storage":"float32","alpha":alpha_mode,"frames":rows}
    path=folder/"manifest.json";path.write_text(json.dumps(m,indent=2)+"\n")
    return path,decoded,m


def rect(poly,x,y):
    return clip_axis(clip_axis(clip_axis(clip_axis(poly,0,x,1),0,x+1,-1),1,y,1),1,y+1,-1)


def box(poly,w,h):
    return max(0,int(np.floor(min(p[0] for p in poly)))),max(0,int(np.floor(min(p[1] for p in poly)))),min(w,int(np.ceil(max(p[0] for p in poly)))),min(h,int(np.ceil(max(p[1] for p in poly))))


def clip_linear(poly,g):
    if not poly:return []
    result=[];a=poly[-1];fa=g[0]*a[0]+g[1]*a[1]+g[2]
    for b in poly:
        fb=g[0]*b[0]+g[1]*b[1]+g[2]
        if (fa<0)!=(fb<0):
            t=fa/(fa-fb);result.append((a[0]+t*(b[0]-a[0]),a[1]+t*(b[1]-a[1])))
        if fb>=0:result.append(b)
        a,fa=b,fb
    return result


def triangle_ids(cols,rows):
    for y in range(rows-1):
        for x in range(cols-1):
            a=y*cols+x
            yield [a,a+1,a+cols+1]
            yield [a,a+cols+1,a+cols]


def outer_indices(cols,rows):
    return [*range(cols),*[y*cols+cols-1 for y in range(1,rows)],
            *[(rows-1)*cols+x for x in range(cols-2,-1,-1)],
            *[y*cols for y in range(rows-2,0,-1)]]


def boundary_reference(points,cols,rows,w,h):
    # Separate signed fan of the authored OUTER boundary. Supports a
    # non-convex silhouette, without reference to interior mesh triangles.
    q=points[outer_indices(cols,rows)];out=np.zeros((h,w),np.float64);a=q[0]
    for j in range(1,len(q)-1):
        b,c=q[j],q[j+1];u,v=b-a,c-a;sign=np.sign(u[0]*v[1]-u[1]*v[0])
        if sign==0:continue
        shape=list(map(tuple,[a,b,c] if sign>0 else [a,c,b]));xl,yl,xh,yh=box(shape,w,h)
        for y in range(yl,yh):
            for x in range(xl,xh):out[y,x]+=sign*area(rect(shape,x,y))
    return np.clip(out,0.,1.)


def oracle(texture,points,w=W,h=H,cols=COLS,rows=ROWS):
    th,tw=texture.shape[:2];u,v=np.meshgrid(np.linspace(0,tw,cols),np.linspace(0,th,rows))
    src=np.stack([u,v],axis=-1).reshape(-1,2)
    X=np.r_[0.,np.arange(tw)+.5,tw];Y=np.r_[0.,np.arange(th)+.5,th]
    assoc=texture.astype(np.float64);assoc[:,:,:3]*=assoc[:,:,3,None]
    out=np.zeros((w*h,4),np.float64);cov=np.zeros((h,w),np.float64)
    for ids in triangle_ids(cols,rows):
        dest=points[ids];inverse=np.linalg.solve(np.c_[dest,np.ones(3)],src[ids])
        shape=list(map(tuple,dest));xl,yl,xh,yh=box(shape,w,h)
        triangles=[];pixels=[]
        for y in range(yl,yh):
            for x in range(xl,xh):
                piece=rect(shape,x,y);a=area(piece)
                if a==0:continue
                cov[y,x]+=a
                s=np.asarray(piece)@inverse[:2]+inverse[2]
                i0,i1=np.clip(np.floor([s[:,0].min()+.5,s[:,0].max()+.5]).astype(int),0,tw)
                j0,j1=np.clip(np.floor([s[:,1].min()+.5,s[:,1].max()+.5]).astype(int),0,th)
                for j in range(j0,j1+1):
                    yy0,yy1=Y[j:j+2];g=inverse[:,1].copy();g[2]-=yy0;gg=-inverse[:,1].copy();gg[2]+=yy1
                    p=clip_linear(clip_linear(piece,g),gg)
                    if not p:continue
                    for i in range(i0,i1+1):
                        xx0,xx1=X[i:i+2];g=inverse[:,0].copy();g[2]-=xx0;gg=-inverse[:,0].copy();gg[2]+=xx1
                        pp=clip_linear(clip_linear(p,g),gg)
                        for k in range(1,len(pp)-1):
                            tri=[pp[0],pp[k],pp[k+1]]
                            if area(tri)>0:triangles.append(tri);pixels.append(y*w+x)
        if not triangles:continue
        tr=np.asarray(triangles);uv=(BARY@tr).reshape(-1,2)@inverse[:2]+inverse[2]
        uv=np.clip(uv-.5,[0,0],[tw-1,th-1]);i=uv.astype(int);j=np.minimum(i+1,[tw-1,th-1]);u,v=(uv-i).T
        colors=assoc[i[:,1],i[:,0]]*((1-u)*(1-v))[:,None]+assoc[i[:,1],j[:,0]]*(u*(1-v))[:,None]+assoc[j[:,1],j[:,0]]*(u*v)[:,None]+assoc[j[:,1],i[:,0]]*((1-u)*v)[:,None]
        d,e=tr[:,1]-tr[:,0],tr[:,2]-tr[:,0];ar=np.abs(d[:,0]*e[:,1]-d[:,1]*e[:,0])*.5
        vals=colors.reshape(-1,3,4).mean(axis=1)*ar[:,None]
        np.add.at(out,pixels,vals)
    boundary=boundary_reference(points,cols,rows,w,h)
    closure=float(np.max(np.abs(cov-boundary)))
    assert closure<2e-10,closure
    return out.reshape(h,w,4).astype(np.float32),boundary,closure


def output_files(directory):
    m=json.loads((directory/"manifest.json").read_text())
    assert m["alpha"]=="associated" and m["storage"]=="float32" and m["rate"]=={"num":RATE[0],"den":RATE[1]}
    out=[]
    for row in m["frames"]:
        p=directory/row["file"];img,head=sdk_read(p)
        assert sha(p)==row["sha256"] and p.stat().st_size==row["bytes"]
        assert head["kimoAlphaMode"]=="associated" and head["kimoPlateFrame"]==row["frame"]
        assert head["kimoPlateRateNum"]==RATE[0] and head["kimoPlateRateDen"]==RATE[1]
        out.append(img)
    return m,np.stack(out)


def preview(img,associated=False):
    # Display-only compositing over checker; the EXRs remain signed/HDR
    # native FLOAT32. Do not display hidden straight RGB as visible color.
    y,x=np.indices(img.shape[:2]);bg=np.where((x//12+y//12)%2,.10,.21).astype(np.float32)
    rgba=img.copy();rgba[:,:,:3]=(rgba[:,:,:3] if associated else rgba[:,:,:3]*rgba[:,:,3,None])+bg[:,:,None]*(1-rgba[:,:,3,None])
    rgba[:,:,3]=1.;return display(rgba)


def proof_panel(out,textures,actual,points,stats):
    canvas=Image.new("RGB",(1018,895),"#111a25");d=ImageDraw.Draw(canvas)
    title=ImageFont.load_default(size=24);body=ImageFont.load_default(size=14)
    d.text((16,8),"KIMO / Reviewed deforming plate warp",font=title,fill="#eef4f8")
    d.text((16,41),"Real CC0 textures, authored moving shared mesh, exact associated reconstruction - no inferred geometry.",font=body,fill="#bad1dd")
    for i in range(4):
        y=82+i*197
        original=preview(textures[i]).resize((320,180),Image.Resampling.NEAREST)
        native=preview(actual[i],True)
        diagnostic=native.copy();pd=ImageDraw.Draw(diagnostic)
        for ids in triangle_ids(COLS,ROWS):
            verts=[tuple(v) for v in points[i][ids]];pd.line(verts+[verts[0]],fill="#fde088",width=1)
        for j,(name,p) in enumerate([("Original reviewed texture",original),("Native deforming plate",native),("Authored mesh overlay",diagnostic)]):
            x=16+332*j;d.text((x,y-16),f"Frame {FIRST+i} | {name}",font=body,fill="#e4edf4");canvas.paste(p,(x,y))
    d.text((16,875),f"Max independent FLOAT32 error {stats['max_rgba_error']:.3g}; max native seam closure {stats['max_native_seam']:.3g}. Display-only checker.",font=body,fill="#b9e0d5")
    canvas.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir()
    textures=[member_image(stock,i) for i in range(4)]
    manifest,textures,doc=author(out/"source-package",textures)
    points=[authored_grid(i) for i in range(4)]
    request={"directory":str(manifest.parent),"manifest_sha256":sha(manifest),"dest_dir":str(out/"warped"),
        "output_width":W,"output_height":H,"columns":COLS,"rows":ROWS,"rate_num":RATE[0],"rate_den":RATE[1],
        "frames":[{"source_frame":FIRST+i,"vertices":v.tolist()} for i,v in enumerate(points)]}
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    tool="warp_verified_mesh_sequence";refusals={}
    with Kimo(exe=str(binary),timeout=240) as k:
        c=k.call
        def reject(name,needle,req):
            target=Path(req["dest_dir"]);existed=target.exists();before=c("get_project")
            try:c(tool,**req)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert target.exists()==existed
                assert c("get_project")==before;refusals[name]=str(e)
            else:raise AssertionError(name)
        def variant(name,**kw):return dict(request,dest_dir=str(out/name),**kw)
        reject("wrong_manifest","manifest SHA",variant("wrong-manifest",manifest_sha256="0"*64))
        reject("wrong_rate","rational source clock mismatch",variant("wrong-rate",rate_num=24,rate_den=1))
        reject("missing_frame","frame count",variant("missing-frame",frames=request["frames"][:3]))
        wrong=copy.deepcopy(request["frames"]);wrong[1]["source_frame"]=FIRST
        reject("duplicate_frame","ordered source frame identity",variant("duplicate-frame",frames=wrong))
        wrong=copy.deepcopy(request["frames"]);wrong[2]["vertices"][8]=wrong[2]["vertices"][0]
        reject("distinct_vertices_touch","touch or coincide",variant("coincident",frames=wrong))
        wrong=copy.deepcopy(request["frames"]);wrong[2]["vertices"][8]=[-5.,-5.]
        reject("fold","folds",variant("fold",frames=wrong))
        # Positive-oriented but twice-wrapped 3x3 fan, all distinct indices.
        q=np.zeros((9,2));q[4]=[100,90]
        for j,i in enumerate([0,1,5,8,7,3]):
            a=j*2*np.pi/3;r=30+j*4;q[i]=q[4]+r*np.array([np.cos(a),np.sin(a)])
        a,b=q[1],q[5];d=b-a;q[2]=(a+b)/2+[d[1],-d[0]]
        a,b=q[3],q[7];d=b-a;q[6]=(a+b)/2+[-d[1],d[0]]
        for ids in triangle_ids(3,3):
            a,b,e=q[ids];u,v=b-a,e-a;assert u[0]*v[1]-u[1]*v[0]>0
        reject("positive_double_winding","overlap",variant("double-winding",columns=3,rows=3,frames=[{"source_frame":FIRST+i,"vertices":q.tolist()} for i in range(4)]))
        source=manifest.parent/doc["frames"][-1]["file"];st=source.stat();old=source.read_bytes()
        decoy=textures[-1].copy();decoy[20,24,0]+=.25;sdk_write(source,decoy,FIRST+3)
        assert source.stat().st_size==st.st_size;os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:reject("same_stat_original_decoy","reviewed SHA256",variant("same-stat"))
        finally:source.write_bytes(old);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        before=c("get_project");reply=c(tool,**request);assert c("get_project")==before and reply["published"]
        output=out/"warped";digest=sha(output/"manifest.json")
        reject("existing_destination","already exists",request);assert sha(output/"manifest.json")==digest
        m,actual=output_files(output)
        assert reply["receipt"]["manifest_sha256"]==digest and [r["frame"] for r in m["frames"]]==list(range(FIRST,FIRST+4))
        # Actual native ordinary verified sequence ingest and associated
        # replay of these exact newly published pictures.
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1])
        c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
        track=c("add_track")["track_id"]
        ingested=c("ingest_verified_exr_sequence",directory=str(output),manifest_sha256=digest,track_id=track,record_start_frame=0)
        assert len(ingested["frames"])==4 and c("verify_original_media")["verified"]==4
        replay=render(c,out/"replayed")
        # The canonical still reader converts stored associated FLOAT
        # to straight FLOAT, and the compositor associates that value
        # again. Match that known single rounding step independently.
        expected=actual.copy()
        np.divide(actual[:,:,:,:3],actual[:,:,:,3,None],out=expected[:,:,:,:3],where=actual[:,:,:,3,None]>0.)
        expected[:,:,:,:3]*=actual[:,:,:,3,None]
        replay_err=float(np.max(np.abs(replay.astype(np.float64)-expected)))
        assert replay_err<2e-6,replay_err
        # Independently SDK-authored associated input profile, plus a
        # late physically invalid alpha frame that must remove staging.
        straight=textures[1][10:30,20:50].copy();associated=straight.copy()
        associated[:,:,:3]*=associated[:,:,3,None]
        ap,_,_=author(out/"associated-source",[associated],first=501,alpha_mode="associated")
        smallpoints=authored_grid(0,64,48,3,3)
        req={"directory":str(ap.parent),"manifest_sha256":sha(ap),"dest_dir":str(out/"associated-output"),
             "output_width":64,"output_height":48,"columns":3,"rows":3,"rate_num":RATE[0],"rate_den":RATE[1],
             "frames":[{"source_frame":501,"vertices":smallpoints.tolist()}]}
        result=c(tool,**req);assert result["published"];_,out_assoc=output_files(out/"associated-output")
        dec=associated.copy();dec[:,:,:3]=np.divide(associated[:,:,:3],associated[:,:,3,None],out=np.zeros_like(associated[:,:,:3]),where=associated[:,:,3,None]>0.)
        ref,_,_=oracle(dec,smallpoints,64,48,3,3)
        associated_err=float(np.max(np.abs(out_assoc[0].astype(np.float64)-ref)))
        assert associated_err<2e-6,associated_err
        bad=straight.copy();bad[3,4,3]=1.5
        bp,_,_=author(out/"bad-alpha-source",[straight,bad],first=601)
        bad_req=dict(req,directory=str(bp.parent),manifest_sha256=sha(bp),dest_dir=str(out/"bad-alpha-output"),frames=[{"source_frame":601+i,"vertices":smallpoints.tolist()} for i in range(2)])
        reject("late_nonphysical_alpha","alpha",bad_req)
        assert not any("bad-alpha-output" in p.name and p.is_dir() for p in out.iterdir())
    stats={"max_rgba_error":0.,"max_native_seam":0.,"max_independent_seam":0.,"bitwise_words":0,
           "native_words":int(actual.size),"replayed_max_error":replay_err,"replayed_bitwise_words":int((replay.view("u4")==expected.view("u4")).sum()),
           "associated_input_max_error":associated_err,"refusals":len(refusals)}
    rows=[]
    for i,metric in enumerate(reply["frame_metrics"]):
        ref,boundary,closure=oracle(textures[i],points[i])
        err=float(np.max(np.abs(actual[i].astype(np.float64)-ref)))
        assert err<2e-6 and metric["max_independent_boundary_area_error"]<2e-9
        assert abs(metric["integrated_geometric_area"]-float(boundary.sum()))<1e-6
        outside=boundary<=1e-13
        assert np.all(actual[i][outside].view("u4")==0)
        if i==0:assert np.max(np.abs(actual[i,:,:,3].astype(np.float64)-boundary))<1e-7
        count=int((actual[i].view("u4")==ref.view("u4")).sum())
        stats["max_rgba_error"]=max(stats["max_rgba_error"],err)
        stats["max_native_seam"]=max(stats["max_native_seam"],metric["max_independent_boundary_area_error"])
        stats["max_independent_seam"]=max(stats["max_independent_seam"],closure)
        stats["bitwise_words"]+=count
        rows.append({"source_frame":FIRST+i,"max_rgba_error":err,"exact_words":count,"exact_transparent_exterior":int(outside.sum()),
                     "independent_mesh_boundary_error":closure,**metric})
        print(rows[-1],flush=True)
    assert np.min(actual[:,:,:,:3])<0. and np.max(actual[:,:,:,:3])>1.
    proof_panel(out,textures,actual,points,stats)
    proof={"binary_sha256":sha(binary),"stock_provenance":PROVENANCE,"input_manifest_sha256":sha(manifest),
           "native_receipt":reply,"verified_ingest":ingested,"stats":stats,"rows":rows,"refusals":refusals,
           "oracle":"Destination-first pixel clipping; independently inverse affine UV cell cuts, symmetric exact degree-two moment rule, independent signed exterior fan.",
           "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps(stats,indent=2))


def associated_endpoints(binary,stock,out):
    """Specific actual SDK associated input alpha-zero transport checks."""
    out.mkdir()
    straight=member_image(stock,1)[:26,78:106].copy()
    assert np.any(straight[:,:,3]==0.) and np.any(straight[:,:,3]>0.)
    associated=straight.copy();associated[:,:,:3]*=associated[:,:,3,None]
    manifest,_,_=author(out/"associated-source",[associated],first=701,alpha_mode="associated")
    points=authored_grid(2,64,48,3,3)
    req={"directory":str(manifest.parent),"manifest_sha256":sha(manifest),"dest_dir":str(out/"native"),
         "output_width":64,"output_height":48,"columns":3,"rows":3,"rate_num":RATE[0],"rate_den":RATE[1],
         "frames":[{"source_frame":701,"vertices":points.tolist()}]}
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(binary),timeout=240) as k:
        c=k.call;before=c("get_project");reply=c("warp_verified_mesh_sequence",**req);assert before==c("get_project")
        _,actual=output_files(out/"native")
        dec=associated.copy();dec[:,:,:3]=np.divide(associated[:,:,:3],associated[:,:,3,None],out=np.zeros_like(associated[:,:,:3]),where=associated[:,:,3,None]>0.)
        ref,_,_=oracle(dec,points,64,48,3,3)
        err=float(np.max(np.abs(actual[0].astype(np.float64)-ref)));assert err<2e-6
        bad=associated.copy();y,x=np.argwhere(bad[:,:,3]==0.)[0];bad[y,x,0]=.5
        badmanifest,_,_=author(out/"emitting-zero-alpha",[bad],first=701,alpha_mode="associated")
        target=out/"unrepresentable-output"
        try:c("warp_verified_mesh_sequence",**dict(req,directory=str(badmanifest.parent),manifest_sha256=sha(badmanifest),dest_dir=str(target)))
        except KimoError as e:assert "nonzero RGB at zero alpha" in str(e);assert not target.exists();assert c("get_project")==before;refusal=str(e)
        else:raise AssertionError("associated zero-alpha emission silently lost")
    proof={"binary_sha256":sha(binary),"receipt":reply,"max_rgba_error":err,
           "bitwise_words":int((actual[0].view("u4")==ref.view("u4")).sum()),
           "verified_words":int(ref.size),"source_exact_zero_alpha_pixels":int((associated[:,:,3]==0.).sum()),
           "refusal":refusal,"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("files_sha256","receipt")},indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ["binary","stock","out"]:p.add_argument(n,type=Path)
    p.add_argument("--associated-endpoints-only",action="store_true")
    a=p.parse_args();(associated_endpoints if a.associated_endpoints_only else run)(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

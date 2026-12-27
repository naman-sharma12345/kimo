#!/usr/bin/env python3
"""Native survey camera resection on a controlled real CC0 stock derivative.

Independent known 3D points and camera poses author visible fiducials onto the
real stock texture. The supplied matches deliberately include erroneous train
observations. This is not a measurement of the stock camera or reconstruction
of captured geometry. The native solver receives explicit coordinates, not
pixel-detected points; a diagnostic overlay is assembled independently.
"""
import argparse,copy,hashlib,json,os,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from planar_donor_stock_proof import W,H,FPS,SOURCE_SHA1,ffmpeg,encode,setup,sha
from verified_lens_stock_proof import read_rgba

LENS={"focal_px":210.,"cx_px":157.2,"cy_px":88.3,"k1":-.18,"k2":.06,"p1":.014,"p2":-.009}
OFFSET=np.array([10000.,-8000.,1500.]);BAD={3,9,17,25,33}
GATES={"ransac_iterations":192,"inlier_threshold_px":.25,"min_train_inlier_fraction":.75,"max_train_rms_px":.05,
       "max_heldout_px":.08,"min_train_hull_fraction":.06,"min_heldout_hull_fraction":.03}


def camera(i):
    # Explicit independent Euler matrices, not the engine's Rodrigues/Jacobian.
    ax,ay,az=.045+i*.008,-.09+i*.017,.025-i*.007
    sx,cx=np.sin(ax),np.cos(ax);sy,cy=np.sin(ay),np.cos(ay);sz,cz=np.sin(az),np.cos(az)
    rx=np.array([[1,0,0],[0,cx,-sx],[0,sx,cx]])
    ry=np.array([[cy,0,sy],[0,1,0],[-sy,0,cy]])
    rz=np.array([[cz,-sz,0],[sz,cz,0],[0,0,1]])
    r=rz@ry@rx;t=np.array([.20+i*.12,-.17+i*.03,1.1-i*.04])-r@OFFSET
    return r,t,-r.T@t


def distort(q):
    x,y=np.moveaxis(q[:,:2]/q[:,2,None],-1,0);u=x*x+y*y
    z=1+LENS["k1"]*u+LENS["k2"]*u*u
    a=x*z+2*LENS["p1"]*x*y+LENS["p2"]*(3*x*x+y*y)
    b=y*z+LENS["p1"]*(x*x+3*y*y)+2*LENS["p2"]*x*y
    return LENS["focal_px"]*np.stack([a,b],axis=-1)+np.array([LENS["cx_px"],LENS["cy_px"]])


def prepare(source,out):
    assert hashlib.sha1(source.read_bytes()).hexdigest()==SOURCE_SHA1
    out.mkdir(parents=True,exist_ok=False)
    raw=ffmpeg(["-threads","1","-i",source,"-vf",f"scale={W}:{H}:flags=lanczos","-frames:v","3","-an","-f","rawvideo","-pix_fmt","rgb48le","pipe:1"])
    stock=np.frombuffer(raw,dtype="<u2").reshape(3,H,W,3).copy()
    points=np.array([[(i-3.5)*.63,(j-2)*.55,4.+((k*13+7)%9)*.33] for k,(j,i) in enumerate(np.ndindex(5,8))])+OFFSET
    held=np.array([k%4==0 or k==39 for k in range(len(points))]);rows=[];frames=[];truth=[]
    yy,xx=np.mgrid[:H,:W];xx=xx+.5;yy=yy+.5
    for k,i in enumerate(points):rows.append({"id":f"p{k:02}","world":i.tolist(),"role":"heldout" if held[k] else "train"})
    for i,original in enumerate(stock):
        r,t,ctr=camera(i);c=points@r.T+t;assert np.all(c[:,2]>0)
        pix=distort(c);assert np.all((pix>.5)&(pix<np.array([W,H])-.5))
        # Render conspicuous independent fiducial rings onto the lossless
        # real texture, with pixel-centered coverage. Source geometry is
        # controlled, known and explicitly authored, not naturally captured.
        authored=original.astype(np.float64)
        for k,(x,y) in enumerate(pix):
            d=np.hypot(xx-x,yy-y)
            coverage=np.clip(1.0-np.abs(d-2.2),0,1)*.9
            color=np.array([65535,48000,5000] if held[k] else [2000,59500,65535],float)
            authored=(1-coverage[:,:,None])*authored+coverage[:,:,None]*color
        frames.append(np.rint(authored).astype("<u2"))
        obs=pix.copy()
        for k in BAD:obs[k]+=[10.,-8.]
        truth.append({"source_frame":i,"rotation":r.tolist(),"translation":t.tolist(),"center":ctr.tolist(),"distorted_pixel":pix.tolist(),"observations":[{"id":f"p{k:02}","pixel":v.tolist()} for k,v in enumerate(obs)]})
    path=out/"reviewed-stock-fiducials.mkv";encode(path,frames)
    return path,np.array(frames),points,rows,held,truth


def read_native_sequence(out,reply):
    directory=Path(reply["directory"]);assert sha(directory/"manifest.json")==reply["manifest_sha256"]
    records=json.loads((directory/"manifest.json").read_text())["frames"];images=[]
    for i,r in enumerate(records):
        p=directory/r["file"];assert r["frame"]==i and sha(p)==r["sha256"]
        im=read_rgba(p);assert np.all(im[:,:,3]==1);images.append(im)
    return np.array(images)


def panel(out,plates,truth,solved,stats,held):
    im=Image.new("RGB",(1320,475),(15,22,32));d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=22);text=ImageFont.load_default(size=15);sub=ImageFont.load_default(size=17)
    d.text((16,12),"KIMO / Native surveyed camera resection on CC0 stock",font=title,fill="#f0f6fa")
    d.text((16,42),"Independent authored 3D fiducials on actual stock texture • known camera geometry, not inferred natural scene geometry",font=text,fill="#b9cfdd")
    for j,(raw,tr,fr,st) in enumerate(zip(plates,truth,solved,stats)):
        x=16+j*434;y=94;scale=1.3
        rgb=np.clip(raw[:,:,:3],0,1);rgb=np.where(rgb<=.0031308,12.92*rgb,1.055*np.power(rgb,1/2.4)-.055)
        p=Image.fromarray(np.uint8(np.round(rgb*255))).resize((416,234),Image.Resampling.NEAREST)
        im.paste(p,(x,y));d.text((x,68),f"Native original frame {j} + independent pose diagnostic",font=sub,fill="#e4eef4")
        # Mark actual returned position over independent authored ring. Red
        # X shows the intentionally incorrect supplied training observation.
        for k,row in enumerate(fr["observations"]):
            px,py=row["projected_distorted_pixel"];a=x+scale*px;b=y+scale*py
            color="#ffcc53" if held[k] else "#47d5ee"
            d.line((a-4,b,a+4,b),fill=color,width=1);d.line((a,b-4,a,b+4),fill=color,width=1)
            if not row["accepted"]:
                px,py=row["observed_pixel"];u=x+scale*px;v=y+scale*py
                d.line((u-4,v-4,u+4,v+4),fill="#ff526c",width=2);d.line((u+4,v-4,u-4,v+4),fill="#ff526c",width=2)
        d.text((x,341),f"24 train inliers / 11 independent held-out",font=text,fill="#9ee5d9")
        d.text((x,366),f"Held-out max {st['heldout_max_px']:.3g} px",font=text,fill="#d3e5f0")
        d.text((x,389),f"Unseen world probes max {st['max_unseen_probe_error_px']:.3g} px",font=text,fill="#d3e5f0")
        d.text((x,412),f"Camera-center error {st['camera_center_error_m']:.3g} m",font=text,fill="#d3e5f0")
    d.text((16,451),"Cyan: training • Gold: frozen holdout • Red X: deliberately incorrect train matches rejected by native fit • Overlay is explanatory",font=text,fill="#b6c9d9")
    im.save(out/"comparison.png")


def run(binary,source,out):
    media,fixture,points,rows,held,truth=prepare(source,out)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";refusals={}
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip=setup(c,media,len(truth))
        native=c("export_scene_linear_exr_sequence",dest_dir=str(out/"native-sources"),start_frame=0,frame_count=3,alpha_mode="associated")
        request={"clip_id":clip,"expect_source_sha256":sha(media),"world_unit":"meters","lens":LENS,"certified_radius":1.5,"gates":GATES,
                 "landmarks":rows,"frames":[{"source_frame":f["source_frame"],"observations":f["observations"]} for f in truth]}
        (out/"reviewed-request.json").write_text(json.dumps(request,indent=2)+"\n")
        response=c("solve_surveyed_camera",**request)
        assert response["registered_frames"]==3 and not response["project_changed"] and response["source_binding"]["file_sha256"]==sha(media)
        changed=copy.deepcopy(request)
        for f in changed["frames"]:
            f["observations"].reverse()
            for o in f["observations"]:
                if o["id"]=="p00":o["pixel"][0]+=.02
        fixed=c("solve_surveyed_camera",**changed)
        for a,b in zip(response["frames"],fixed["frames"]):
            assert a["world_to_camera_rotation"]==b["world_to_camera_rotation"] and a["world_to_camera_translation"]==b["world_to_camera_translation"]
        def reject(name,needle,alter):
            bad=copy.deepcopy(request);alter(bad)
            try:c("solve_surveyed_camera",**bad)
            except KimoError as e:
                assert needle in str(e),(name,str(e));refusals[name]=str(e)
            else:raise AssertionError(name)
        reject("wrong_source_hash","SHA256",lambda r:r.update(expect_source_sha256="0"*64))
        reject("heldout_last_frame","held-out maximum",lambda r:r["frames"][-1]["observations"][0]["pixel"].__setitem__(0,r["frames"][-1]["observations"][0]["pixel"][0]+2.))
        reject("coplanar_world","coplanar",lambda r:[v["world"].__setitem__(2,1505.) for v in r["landmarks"]])
        reject("duplicate_source_frame","strictly increasing",lambda r:r["frames"][2].update(source_frame=1))
        reject("folded_lens","Jacobian",lambda r:r["lens"].update(k1=-1.,k2=0.))
        reject("aliased_holdout_world","alias",lambda r:r["landmarks"][0].update(world=r["landmarks"][1]["world"]))
        reject("unknown_match_id","unknown landmark",lambda r:r["frames"][0]["observations"][2].update(id="not-reviewed"))
        noisy=copy.deepcopy(request)
        for f in noisy["frames"]:
            for k0,o in enumerate(f["observations"]):
                o["pixel"][0]+=.012*np.sin(k0*1.3);o["pixel"][1]+=.012*np.cos(k0*.7)
        noisy_result=c("solve_surveyed_camera",**noisy)
        repeat=c("solve_surveyed_camera",**request)
        assert repeat==response
    images=read_native_sequence(out,native)
    native_raster_error=float(np.max(np.abs(images[:,:,:,:3].astype(np.float64)-fixture.astype(np.float64)/65535.)))
    assert native_raster_error<1e-6,native_raster_error
    stats=[];probes=OFFSET+np.array([[-1.7,.4,5.1],[1.1,-.2,7.2],[.13,.97,4.91],[-.3,-.7,6.98],[.41,-.3,8.15]])
    for tr,res,noisy in zip(truth,response["frames"],noisy_result["frames"]):
        i=tr["source_frame"];r,t,center=camera(i);pose=np.asarray(res["world_to_camera_rotation"]);trans=np.asarray(res["world_to_camera_translation"])
        matrix=np.asarray(res["ideal_projection_matrix_row_major"]);ctr=np.asarray(res["camera_center_world"])
        expect=np.asarray(tr["distorted_pixel"]);actual=np.asarray([o["projected_distorted_pixel"] for o in res["observations"]]);
        max_pixel=float(np.max(np.linalg.norm(actual-expect,axis=1)));rot=float(np.max(np.abs(pose-r)));center_error=float(np.linalg.norm(ctr-center))
        # Unobserved world points from independent true geometry, tested by
        # the returned full projection matrix then independent distortion.
        h=np.column_stack([probes,np.ones(len(probes))])@matrix.T
        ideal=(h[:,:2]/h[:,2,None]-[LENS["cx_px"],LENS["cy_px"]])/LENS["focal_px"]
        predicted=distort(np.column_stack([ideal,np.ones(len(probes))]));oracle=distort(probes@r.T+t)
        probe_error=float(np.max(np.linalg.norm(predicted-oracle,axis=1)))
        noisy_center_error=float(np.linalg.norm(np.asarray(noisy["camera_center_world"])-center))
        assert res["train_inliers"]==24 and {int(o["id"][1:]) for o in res["observations"] if not o["accepted"]}==BAD
        assert max_pixel<1e-6 and probe_error<1e-6 and rot<1e-8 and center_error<1e-7,(i,max_pixel,probe_error,rot,center_error)
        assert noisy["train_inliers"]==24 and noisy["train_rms_px"]<.025 and noisy["heldout_max_px"]<.035 and noisy_center_error<.006,(i,noisy_center_error,noisy["heldout_max_px"])
        stats.append({"frame":i,"inliers":res["train_inliers"],"heldout":int(held.sum()),"train_rms_px":res["train_rms_px"],"heldout_max_px":res["heldout_max_px"],"max_all_40_known_projection_error_px":max_pixel,"max_unseen_probe_error_px":probe_error,"rotation_max_abs_error":rot,"camera_center_error_m":center_error,
                      "normal_eigenvalue_ratio":res["pose_normal_eigenvalue_ratio"],"train_hull_fraction":res["train_hull_fraction"],"heldout_hull_fraction":res["heldout_hull_fraction"],"noisy_train_rms_px":noisy["train_rms_px"],"noisy_heldout_max_px":noisy["heldout_max_px"],"noisy_camera_center_error_m":noisy_center_error})
    panel(out,images,truth,response["frames"],stats,held)
    proof={"binary_sha256":sha(binary),"source_page":"https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm","author":"bellergy","license":"CC0 1.0","original_sha1":SOURCE_SHA1,"original_sha256":sha(source),"controlled_stock_sha256":sha(media),
           "scope":"Real stock footage used as texture under independently authored known-geometry fiducial rings and correspondences. Native camera resection does NOT detect features or recover actual source camera/motion or captured set geometry. Native source EXR output, independent diagnostic overlay.","native_source_full_rgb_error":native_raster_error,"native_response":response,"noisy_response":noisy_result,"heldout_change_and_reordered_observations_pose_identical":True,"repeat_after_refusals_identical":True,"refusals":refusals,"independent_truth":truth,"stats":stats,
           "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({"stats":stats,"refusals":refusals,"native_source_full_rgb_error":native_raster_error,"panel_sha256":sha(out/"comparison.png")},indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("source",type=Path);a.add_argument("out",type=Path);p=a.parse_args()
    run(p.binary.resolve(),p.source.resolve(),p.out.resolve())

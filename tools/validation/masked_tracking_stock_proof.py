#!/usr/bin/env python3
"""Actual masked planar tracking: real stock, controlled equivalent variants.

An original CC0 texture is physically translated on the authored pixel grid.
Two lossless variant plates contain radically different hidden foreground
colors but exact identical visible pixels and visibility masks. Exact native
track/loss/fit agreement is a metamorphic test of exclusion, not a claim of
automatic segmentation or ground-truth correspondence in natural motion.
"""
import argparse,hashlib,json,os,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from planar_donor_stock_proof import W,H,FPS,SOURCE_SHA1,ffmpeg,encode,mask,translate,sha,rgba,setup
ROI=[.085,.12,.915,.12,.915,.90,.085,.90]
SHIFTS=[(0,0),(2,1),(4,2),(6,3)]


def prepare(source,out):
    assert hashlib.sha1(source.read_bytes()).hexdigest()==SOURCE_SHA1
    out.mkdir(parents=True,exist_ok=False)
    b=ffmpeg(["-threads","1","-i",source,"-vf",f"scale={W}:{H}:flags=lanczos","-frames:v","1","-an","-f","rawvideo","-pix_fmt","rgb48le","pipe:1"])
    base=np.frombuffer(b,dtype="<u2").reshape(H,W,3).copy()
    yy,xx=np.mgrid[:H,:W]
    a=[];b=[];refs=[];ms=[]
    for f,(dx,dy) in enumerate(SHIFTS):
        physical=translate(base,dx,dy)
        visible=(xx>=dx)&(yy>=dy)
        # Moving/expanding foreground cuts across real water texture; later
        # shrinking mask must not resurrect already-lost feature tracks.
        l,r,t,bot=(56,142,68,131) if f==1 else (83,110,84,109)
        visible[t:bot,l:r]=False
        v0=physical.copy();v1=physical.copy()
        tiles=((xx//3+yy//3+f)&1).astype(bool)
        p0=np.where(tiles[:,:,None],[65000,2500,6000],[3000,62000,59000]).astype(np.uint16)
        p1=np.where(tiles[:,:,None],[2500,3500,65000],[62000,59000,7000]).astype(np.uint16)
        v0[~visible]=p0[~visible];v1[~visible]=p1[~visible]
        assert np.array_equal(v0[visible],v1[visible]);assert np.all(np.any(v0[~visible]!=v1[~visible],axis=1))
        a.append(v0);b.append(v1);ms.append(visible)
        refs.append({"frame":f,"visibility":mask(out/f"visibility-{f}.kimopx",visible)})
    a_path=out/"variant-a.mkv";b_path=out/"variant-b.mkv"
    encode(a_path,a);encode(b_path,b)
    prov={"source_page":"https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm","author":"bellergy","license":"CC0 1.0",
        "original_sha1":SOURCE_SHA1,"original_sha256":sha(source),"shifts_px":SHIFTS,"variant_sha256":[sha(a_path),sha(b_path)],
        "masks":refs,"scope":"Actual real stock texture, authored integer translations and authored differing foreground/visibility masks; not an unlabeled natural-motion tracking ground truth."}
    (out/"prepared.json").write_text(json.dumps(prov,indent=2)+"\n")
    return [a_path,b_path],ms,prov


def track_variant(binary,path,variant,masks,out):
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip=setup(c,path,4)
        for i in range(4):c("render_float_exr",time=i/FPS,path=str(out/f"native-{variant}-{i}.exr"))
        t=c("track_features_masked",clip_id=clip,expect_source_sha256=sha(path),start=0,end=3,roi=ROI,masks=masks,
            max_features=200,min_distance=4,window=5,levels=2,fb_threshold_px=.12,holdout_every=4,
            min_train=12,min_heldout=6,min_train_hull_fraction=.10,min_heldout_hull_fraction=.05,max_heldout_p95_px=.25)
        i=c("track_set_info",track_id=t["track_id"],frames=[0,1,2,3],include_status=True)
        f=c("fit_track_homography",track_id=t["track_id"],corners=ROI,smooth=0,f_scale_px=.05,ransac_threshold_px=.10,include_rows=True)
        h=c("fit_info",fit_id=f["fit_id"],frames=[0,1,2,3])
        (out/f"masked-{variant}.json").write_text(json.dumps({"track":t,"positions":i,"fit":f,"H":h},indent=2)+"\n")
    return t,i,f,h


def display(p):
    px=np.clip(p[:,:,:3],0,1);s=np.where(px<=.0031308,12.92*px,1.055*np.power(px,1/2.4)-.055)
    return Image.fromarray(np.uint8(np.rint(np.clip(s,0,1)*255)))


def panel(out,masks,meta):
    im=Image.new("RGB",(1040,748),(13,20,29));d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=22);font=ImageFont.load_default(size=15);sub=ImageFont.load_default(size=16)
    d.text((16,12),"KIMO / Hidden pixels cannot contaminate visibility-aware tracking",font=title,fill="#edf4fa")
    d.text((16,43),"Actual native CC0-derived pictures. Only the explicitly hidden pixels differ between versions A and B.",font=font,fill="#b1c6d5")
    for j,t in enumerate(["Native input A","Native input B","Visible measurements only"]):d.text((16+j*340,77),t,font=sub,fill="#edf4fa")
    feats=meta["feature_data"]
    for row,f in enumerate((0,1,3)):
        y=122+row*197
        d.text((16,y-19),f"Frame {f}: authored shift {SHIFTS[f]}",font=font,fill="#b1c6d5")
        va=rgba(out/f"native-a-{f}.exr");vb=rgba(out/f"native-b-{f}.exr")
        for j,v in enumerate((va,vb)):im.paste(display(v),(16+j*340,y))
        dark=va.copy();dark[~masks[f],:3]=0
        p=display(dark);draw=ImageDraw.Draw(p)
        for q in feats:
            point=q["positions"][f]
            if point["alive"]:
                x,yy=point["xy"];color="#8cf9ed" if q["role"]=="held_out" else "#74fa67"
                draw.ellipse((x-1.6,yy-1.6,x+1.6,yy+1.6),outline=color,width=1)
        im.paste(p,(696,y))
    d.text((16,721),"Green: alive train features | Cyan: held-out | Black: excluded pixels. Feature overlays are display-only.",font=font,fill="#b1c6d5")
    im.save(out/"comparison.png")


def run(binary,source,out,prepare_only=False):
    paths,masks,prov=prepare(source,out)
    if prepare_only:return
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    a,b=track_variant(binary,paths[0],"a",prov["masks"],out),track_variant(binary,paths[1],"b",prov["masks"],out)
    assert a[0]["visibility"]==b[0]["visibility"]
    assert a[1]["feature_data"]==b[1]["feature_data"]
    assert a[2]["summary"]==b[2]["summary"]
    assert a[0]["source_binding"]["file_sha256"]!=b[0]["source_binding"]["file_sha256"]
    hs0=[f["H_px"] for f in a[3]["frames_data"]];hs1=[f["H_px"] for f in b[3]["frames_data"]];assert hs0==hs1
    assert a[0]["visibility"]["ready_for_fit"] and a[0]["visibility"]["permanent_losses"]
    for feat in a[1]["feature_data"]:
        dead=feat["died_at_frame"]
        if dead is not None:
            assert feat["lost_reason"] and all(not f["alive"] and f["xy"]==feat["positions"][dead-1]["xy"] for f in feat["positions"][dead:])
    xy=np.array([[x,y,1.] for x in np.linspace(.12*W,.88*W,17) for y in np.linspace(.15*H,.87*H,13)])
    errors=[];native_pixels=[]
    for f,(dx,dy) in enumerate(SHIFTS):
        mat=np.asarray(hs0[f]);q=xy@mat.T
        errors.append(float(np.linalg.norm(q[:,:2]/q[:,2:]-xy[:,:2]-[dx,dy],axis=1).max()))
        va=rgba(out/f"native-a-{f}.exr");vb=rgba(out/f"native-b-{f}.exr");v=masks[f]
        assert np.array_equal(va[v].view(np.uint32),vb[v].view(np.uint32))
        hidden=int(np.any(va[~v,:3]!=vb[~v,:3],axis=1).sum())
        assert hidden==int((~v).sum())
        native_pixels.append({"frame":f,"exact_visible_rgba_pixels":int(v.sum()),"differing_hidden_rgb_pixels":hidden})
    assert max(errors)<.3,errors
    panel(out,masks,a[1])
    reasons={}
    for v in a[0]["visibility"]["permanent_losses"]:reasons[v["reason"]]=reasons.get(v["reason"],0)+1
    proof={"binary_sha256":sha(binary),"provenance":prov,"native_variant_pixels":native_pixels,
        "native_features":a[0]["features"],"permanent_loss_reasons":reasons,
        "visibility_admission":a[0]["visibility"]["rows"],"all_feature_positions_status_loss_reasons_exact":True,"all_fit_matrices_exact":True,
        "known_shift_max_errors_px":errors,"fit_heldout_p95_px":a[2]["summary"]["fit_worst_frame_p95_px"],
        "files_sha256":{p.name:sha(p) for p in out.iterdir() if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(proof,indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("source",type=Path);p.add_argument("out",type=Path);p.add_argument("--prepare-only",action="store_true")
    a=p.parse_args();run(a.binary.resolve(),a.source.resolve(),a.out.resolve(),a.prepare_only)

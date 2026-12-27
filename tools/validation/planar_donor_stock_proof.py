#!/usr/bin/env python3
"""Controlled real-CC0 stock donor repair, no generative fill.

Use the original SHA-verified silent speedboat stock clip. Derive one
lossless native-size RGB16 clean frame, keep it withheld from the command,
then author four distinct translated/obstructed real-pixel plates and masks.
Every donor is incomplete. Measure a real KLT fit and independently check
known translation and full-frame EXRs; never claim physical ground truth
for an unannotated natural shot.
"""
from pathlib import Path
import argparse, hashlib, json, os, struct, subprocess, sys
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
import numpy as np
import OpenEXR
from PIL import Image, ImageDraw, ImageFont
W,H,FPS=320,180,25
SOURCE_SHA1="c696ff910e3b1f0812b418f39902f472d5be1b8b"
SHIFTS=[(0,0),(2,1),(-3,2),(1,-2)]
ROI=[.11,.12,.89,.12,.89,.89,.11,.89]
X0,X1,Y0,Y1=135,214,88,126


def hash_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha(p):
    return hash_bytes(p.read_bytes())


def ffmpeg(args, data=None):
    return subprocess.run(["ffmpeg","-v","error","-filter_threads","1",*map(str,args)],
                          input=data, check=True, stdout=subprocess.PIPE).stdout


def mask(path, bits):
    rgb=np.repeat(bits.astype("<f4")[:,:,None],4,axis=2)
    rgb[:,:,3]=1.
    b=b"KIMOPX01"+struct.pack("<II",W,H)+rgb.tobytes()
    path.write_bytes(b)
    return {"path":str(path), "sha256":hash_bytes(b)}


def encode(path, frames):
    payload=b"".join(np.asarray(x,dtype="<u2").tobytes() for x in frames)
    ffmpeg(["-f","rawvideo","-pix_fmt","rgb48le","-s",f"{W}x{H}","-r",FPS,"-i","pipe:0",
            "-frames:v",len(frames),"-an","-c:v","ffv1","-level","3","-slicecrc","1",
            "-pix_fmt","gbrp16le","-threads","1","-n",path],payload)
    decoded=ffmpeg(["-threads","1","-i",path,"-f","rawvideo","-pix_fmt","rgb48le","pipe:1"])
    assert decoded==payload,"lossless donor-fixture round trip changed original RGB16 code words"


def translate(frame,dx,dy,fill=0):
    result=np.full_like(frame,fill)
    x0,x1=max(0,-dx),min(W,W-dx);y0,y1=max(0,-dy),min(H,H-dy)
    result[y0+dy:y1+dy,x0+dx:x1+dx]=frame[y0:y1,x0:x1]
    return result


def prepare(source,out):
    assert hashlib.sha1(source.read_bytes()).hexdigest()==SOURCE_SHA1
    out.mkdir(parents=True,exist_ok=False)
    raw=ffmpeg(["-threads","1","-i",source,"-vf",f"scale={W}:{H}:flags=lanczos",
                "-frames:v","1","-an","-f","rawvideo","-pix_fmt","rgb48le","pipe:1"])
    assert len(raw)==W*H*6
    base=np.frombuffer(raw,dtype="<u2").reshape(H,W,3).copy()
    region=np.zeros((H,W),bool)
    region[Y0:Y1,X0:X1]=True
    target=base.copy();target[region]=[54200,7200,10500]
    frames=[target];donors=[]
    for j,(dx,dy) in enumerate(SHIFTS[1:],1):
        # Obstruction in three genuinely incomplete, differently positioned
        # disjoint subregions. Visibility is conservative, with a 2-pixel
        # margin around the colored foreign patch. Source stock itself was
        # not altered; these are controlled derivatives.
        obstruction=np.zeros((H,W),bool)
        l=X0+4+(j-1)*24;r=l+11
        obstruction[Y0+4:Y1-4,l:r]=True
        visible=np.ones((H,W),bool)
        visible[Y0+2:Y1-2,l-2:r+2]=False
        assert np.any(region&~visible)
        altered=base.copy();altered[obstruction]=[[65000,8000,8000],[2000,62000,8000],[7000,6000,63000]][j-1]
        frames.append(translate(altered,dx,dy))
        donors.append({"frame":j,"visibility":mask(out/f"visibility-{j}.kimopx",translate(visible,dx,dy,False))})
    region_ref=mask(out/"region.kimopx",region)
    source_plate=out/"controlled-source.mkv";withheld=out/"withheld-clean.mkv"
    encode(source_plate,frames);encode(withheld,[base])
    provenance={"source_page":"https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm",
        "author":"bellergy","license":"CC0 1.0","original_sha1":SOURCE_SHA1,"original_sha256":sha(source),
        "controlled_source_sha256":sha(source_plate),"withheld_clean_sha256":sha(withheld),
        "shifts_px":SHIFTS,"region":region_ref,"donors":donors,
        "scope":"One actual real stock frame, translated into four controlled lossless frames with authored foreign obstructions. No genuine missing content beyond this controlled fixture."}
    (out/"prepared.json").write_text(json.dumps(provenance,indent=2)+"\n")
    return source_plate,withheld,region,provenance


def rgba(path):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        q=np.stack([f.channels()[n].pixels for n in "RGBA"],axis=-1)
        assert q.shape==(H,W,4) and np.isfinite(q).all() and np.all(q[:,:,3]==1.)
        assert q.dtype==np.float32
        return q


def setup(c,source,count):
    c("new_project",width=W,height=H,fps=FPS)
    c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
    asset=c("import_media",path=str(source))["asset_id"];tr=c("add_track")["track_id"]
    return c("add_clip",track_id=tr,asset_id=asset,source_type="media",start=0,duration=count/FPS,fit="stretch")["clip_id"]


def contact(out,damaged,restored,truth,region):
    def display(p):
        px=np.clip(p[:,:,:3],0,1)
        srgb=np.where(px<=.0031308,12.92*px,1.055*np.power(px,1/2.4)-.055)
        return Image.fromarray(np.uint8(np.rint(np.clip(srgb,0,1)*255)))
    im=Image.new("RGB",(1040,500),(18,24,34));draw=ImageDraw.Draw(im)
    font=ImageFont.load_default(size=18);small=ImageFont.load_default(size=15)
    draw.text((16,12),"KIMO / Controlled real-stock repair from incomplete visible donors",font=font,fill="#f0f4fa")
    for j,(label,data) in enumerate([("Author-obstructed target",damaged),("Native restored plate",restored),("Withheld original stock",truth)]):
        x=16+j*340
        draw.text((x,48),label,font=small,fill="#dbe8fa")
        picture=display(data);im.paste(picture,(x,75))
        crop=picture.crop((X0-8,Y0-8,X1+8,Y1+8)).resize((320,170),Image.Resampling.LANCZOS)
        draw.text((x,269),"Selected region detail",font=small,fill="#b3bfd1");im.paste(crop,(x,295))
    draw.text((16,474),"Source: actual CC0 pixels. Obstruction and plane motion deliberately authored; not natural occlusion or AI generation.",font=small,fill="#b8c6d9")
    im.save(out/"comparison.png")


def run(binary,source,out,prepare_only=False):
    plate,withheld,region,prov=prepare(source,out)
    if prepare_only:return
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip=setup(c,plate,4)
        for i in range(4):
            c("render_float_exr",time=i/FPS,path=str(out/f"native-source-{i}.exr"))
        track=c("track_features",clip_id=clip,roi=ROI,start=0,end=3,max_features=220,min_distance=4,window=12,levels=2,fb_threshold_px=.12)
        assert track["source_binding"]["file_sha256"]==prov["controlled_source_sha256"]
        fit=c("fit_track_homography",track_id=track["track_id"],corners=ROI,smooth=0,f_scale_px=.05,ransac_threshold_px=.10,include_rows=True)
        # Ground truth is independently authored integer translations here.
        f=c("fit_info",fit_id=fit["fit_id"],frames=[0,1,2,3])
        (out/"fit.json").write_text(json.dumps({"track":track,"fit":fit,"H":f},indent=2)+"\n")
        xy=np.array([[x,y,1.] for x in np.linspace(X0-1,X1,17) for y in np.linspace(Y0-1,Y1,13)])
        shift_errors=[]
        for d,(dx,dy) in zip(f["frames_data"],SHIFTS):
            mat=np.asarray(d["H_px"]);q=xy@mat.T
            e=np.max(np.linalg.norm(q[:,:2]/q[:,2:]-xy[:,:2]-[dx,dy],axis=1))
            shift_errors.append(float(e))
        assert max(shift_errors)<.3,shift_errors
        req=dict(fit_id=fit["fit_id"],expect_source_sha256=prov["controlled_source_sha256"],target_frame=0,region=prov["region"],donors=prov["donors"],min_visible_donors=2,min_heldout=6,max_heldout_p95_px=.25,max_disagreement=.15,path=str(out/"restored.exr"))
        report=c("assemble_planar_donor_plate",**req)
    # A separate native process renders the independently withheld known clean
    # original frame. It was never imported into the assembly session.
    with Kimo(exe=str(binary),timeout=120) as k:
        setup(k.call,withheld,1)
        k.call("render_float_exr",time=0,path=str(out/"truth.exr"))
    a,b,t=(rgba(out/n) for n in ("native-source-0.exr","restored.exr","truth.exr"))
    assert np.array_equal(a[~region].view(np.uint32),b[~region].view(np.uint32))
    source_original_error=float(np.max(np.abs(a[~region]-t[~region])))
    assert source_original_error==0.
    old=float(np.mean((a[region,:3].astype(np.float64)-t[region,:3])**2))
    new=float(np.mean((b[region,:3].astype(np.float64)-t[region,:3])**2))
    assert old>0 and new<old*.01,(old,new)
    assert report["selected_pixels"]==int(region.sum()) and report["min_visible_seen"]==2
    assert sha(plate)==prov["controlled_source_sha256"] and sha(withheld)==prov["withheld_clean_sha256"]
    contact(out,a,b,t,region)
    proof={"binary_sha256":sha(binary),"provenance":prov,"fit_known_shift_max_px":shift_errors,
       "native_report":report,"target_MSE":old,"restored_MSE":new,"MSE_reduction_fraction":1-new/old,
       "exact_unchanged_pixels":int((~region).sum()),"native_target_original_exterior_error":source_original_error,
       "hashes":{p.name:sha(p) for p in out.iterdir() if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(proof,indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("source",type=Path);a.add_argument("out",type=Path);a.add_argument("--prepare-only",action="store_true");q=a.parse_args()
    run(q.binary.resolve(),q.source.resolve(),q.out.resolve(),q.prepare_only)

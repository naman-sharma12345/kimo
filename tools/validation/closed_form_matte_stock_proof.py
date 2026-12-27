#!/usr/bin/env python3
"""Controlled matting of real CC0 texture with known authored transparency.

The foreground texture is an actual verified clean speedboat stock frame;
the transparency shape and green-screen plate are authored, with known
physical alpha, and a different actual CC0 mountain frame is the replacement.
This is a difficult controlled textured color-line case, not a measured
natural hair segmentation benchmark. Independent dense matting solution and
physical truth are separate and both reported (including worst-pixel error).
"""
import argparse, hashlib, json, os, struct, subprocess, sys, time
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
os.environ.setdefault("OMP_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
import closed_form_matte_proof as base

W,H=base.W,base.H
BG=np.array([.025,.82,.04],dtype=np.float64)
PLATES=("source","trimap","clean","replacement","foreground")
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def resize_linear(rgb):
    # Centered crop preserves target aspect before independent per-channel
    # linear Lanczos resampling; no gamma-domain interpolation.
    h,w=rgb.shape[:2];want=round(h*W/H)
    if w>=want:rgb=rgb[:,(w-want)//2:(w-want)//2+want]
    else:
        want=round(w*H/W);rgb=rgb[(h-want)//2:(h-want)//2+want]
    return np.stack([np.asarray(Image.fromarray(rgb[:,:,j].astype(np.float32)).resize((W,H),Image.Resampling.LANCZOS)) for j in range(3)],axis=-1)
def read_any(p):
    with OpenEXR.File(str(p),separate_channels=True) as f:
        return np.stack([f.channels()[c].pixels for c in "RGBA"],axis=-1)
def write(out,n,v):
    (out/f"{n}.kimopx").write_bytes(b"KIMOPX01"+struct.pack("<II",W,H)+v.astype("<f4").tobytes())
    OpenEXR.File(base.HEAD,{ch:v[:,:,i].copy() for i,ch in enumerate("RGBA")}).write(str(out/f"{n}.exr"))
    assert np.array_equal(base.read_exr(out/f"{n}.exr").view(np.uint32),v.view(np.uint32))
def prepare(prior,stock,out):
    out.mkdir(parents=True,exist_ok=True)
    if any(out.iterdir()):raise FileExistsError(out)
    old=json.loads((prior/"proof.json").read_text());meta=json.loads((prior/"prepared.json").read_text())
    src=prior/"clean.exr";assert sha(src)==old["file_sha256"]["clean.exr"]
    fg=resize_linear(read_any(src)[:,:,:3])
    mountain=stock/"mthood.webm";want=meta["source_provenance"][mountain.name]["sha1"]
    assert hashlib.sha1(mountain.read_bytes()).hexdigest()==want
    # Decode ONE clean authorized stock frame. Explicitly assume sRGB EOTF
    # as in prior controlled SDR benchmark; not measured scene radiance.
    cmd=["ffmpeg","-v","error","-threads","1","-ss","0.4","-i",str(mountain),"-an","-filter_threads","1","-vf","scale=320:180:force_original_aspect_ratio=increase:flags=lanczos,crop=320:180","-frames:v","1","-pix_fmt","rgb24","-f","rawvideo","-"]
    raw=subprocess.run(cmd,check=True,capture_output=True).stdout
    rgb=np.frombuffer(raw,np.uint8).reshape(180,320,3).astype(np.float64)/255
    new=resize_linear(np.where(rgb<=.04045,rgb/12.92,((rgb+.055)/1.055)**2.4))
    truth,tri=base.feather()
    observed=truth[:,:,None]*fg+(1-truth[:,:,None])*BG
    plates={"source":base.rgba(observed,1),"trimap":base.rgba(np.zeros(3),tri),"clean":base.rgba(BG,1),
            "replacement":base.rgba(new,1),"foreground":base.rgba(fg,1)}
    for n,v in plates.items():write(out,n,v)
    dense,stats=base.dense_reference(plates["source"],tri)
    delta=np.abs(plates["source"][:,:,:3]-plates["clean"][:,:,:3].astype(np.float64))
    feasible=(dense==0)
    # The known-background algebra must be physically possible at every
    # estimated zero-alpha pixel. Do not suppress impossible recovery.
    assert np.all(delta[feasible]<=1e-5*np.maximum(1,np.maximum(np.abs(plates["source"][:,:,:3][feasible]),np.abs(plates["clean"][:,:,:3][feasible]))))
    np.savez_compressed(out/"reference.npz",truth=truth,dense=dense,**plates)
    fields={"scope":"real CC0 stock foreground texture plus independently authored feather transparency and known green-screen background; actual separate stock replacement; not natural matting segmentation",
       "sdk_version":OpenEXR.__version__,"raster":[W,H],"prior_clean_exr_sha256":sha(src),
       "foreground_provenance":meta["source_provenance"]["speedboat.webm"],"replacement_provenance":meta["source_provenance"]["mthood.webm"],"license":meta["license"],
       "source_interpretation":meta["interpretation"],"replacement_decode":cmd,
       "known_plate_rgb":BG.tolist(),"dense_reference_math":stats,
       "dense_vs_truth_max_abs_error":float(np.max(np.abs(dense-truth))),
       "dense_vs_truth_rms":float(np.sqrt(np.mean((dense-truth)**2))),
       "truth_fractional_pixels":int(((truth>0)&(truth<1)).sum()),
       "hard_foreground":int((tri==1).sum()),"hard_background":int((tri==0).sum()),
       "source_sha256":{p.name:sha(p) for p in out.iterdir()}}
    (out/"prepared.json").write_text(json.dumps(fields,indent=2)+"\n")
    print(json.dumps({k:v for k,v in fields.items() if k!="source_sha256"},indent=2))
def visual(out,source,trimap,matte,actual,ideal,new,fme,fre):
    def pix(a,gray=False):
        a=np.clip(a,0,1)
        if gray:a=np.repeat(a[:,:,None],3,axis=2)
        else:a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(a*255))).resize((W*3,H*3),Image.Resampling.NEAREST)
    opts=[("1  Real texture on authored green screen",source,False),("2  Explicit trimap",trimap,True),("3  Actual Kimo alpha estimate",matte,True),
          ("4  Actual CC0 replacement plate",new,False),("5  Actual Kimo recomposite",actual,False),("6  Independent physical ideal",ideal,False)]
    img=Image.new("RGB",(W*9+76,H*6+166),(14,19,28));d=ImageDraw.Draw(img)
    title=ImageFont.load_default(size=23);caption=ImageFont.load_default(size=15);small=ImageFont.load_default(size=14)
    d.text((16,12),"KIMO / Textured foreground matting with known backing plate",font=title,fill=(232,243,252))
    d.text((16,44),"Real CC0 speedboat texture and mountain backdrop; transparency authored for a measured test.",font=small,fill=(170,193,216))
    for i,(name,a,gray) in enumerate(opts):
        x=16+(W*3+22)*(i%3);y=86+(H*3+46)*(i//3)
        d.text((x,y-20),name,font=caption,fill=(202,227,245));img.paste(pix(a,gray),(x,y))
    d.text((16,H*6+139),f"Physical alpha RMS {fre:.4f}; worst-pixel deviation {fme:.4f}. Not exact natural segmentation.",font=small,fill=(178,199,215))
    img.save(out/"comparison.png")
def run(binary,out):
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    prep=json.loads((out/"prepared.json").read_text())
    for p,h in prep["source_sha256"].items():assert sha(out/p)==h
    outputs=["source-render.exr","matte-render.exr","cutout-black.exr","recomposite.exr","cutout.kimo.json","recomposite.kimo.json","comparison.png","proof.json"]
    assert not any((out/n).exists() for n in outputs) and not list(out.glob("alpha-*.png"))
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(binary),timeout=120) as k:
        c=k.call;c("new_project",width=W,height=H,fps=24);c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_transfer":0,"input_gamut":0,"working_gamut":0,
            "output_transfer":1,"output_gamut":0,"tone_map":False,"gamut_compress":False})
        def clip(n,start):
            track=c("add_track",name=n)["track_id"];a=c("import_media",path=str(out/f"{n}.kimopx"))["asset_id"]
            return c("add_clip",track_id=track,asset_id=a,source_type="media",start=start,duration=1)["clip_id"]
        replacement=clip("replacement",2);source=clip("source",0);trimap=clip("trimap",2);clean=clip("clean",2)
        def render(n):
            r=c("render_float_exr",time=.5,path=str(out/n));assert not r["output_transform_applied"]
        def attach(mode):
            nodes=[{"id":"trimap","type":"input"}];inputs={"source":"__frame__","trimap":"trimap"};bindings={"trimap":trimap}
            if mode=="clean_plate_cutout":
                nodes.append({"id":"clean","type":"input"});inputs["background"]="clean";bindings["clean"]=clean
            nodes.append({"id":"recover","type":"closed_form_matte","inputs":inputs,
                "params":{"output":mode,"epsilon":base.EPS,"tolerance":base.TOL,"iterations":1024}})
            return c("add_vfx_graph",clip_id=source,graph={"nodes":nodes,"output":"recover"},clip_inputs=bindings,hide_inputs=True,fade=0)["effect_id"]
        render("source-render.exr");c("move_clip",clip_id=trimap,start=0)
        fx=attach("matte");render("matte-render.exr");c("remove_effect",clip_id=source,effect_id=fx)
        c("move_clip",clip_id=clean,start=0);attach("clean_plate_cutout");c("save_project",path=str(out/"cutout.kimo.json"));render("cutout-black.exr")
        c("export_alpha",path=str(out/"alpha-%05d.png"),format="png16",start=.5,end=13/24,audio=False)
        c("move_clip",clip_id=replacement,start=0);c("save_project",path=str(out/"recomposite.kimo.json"));render("recomposite.exr")
    with np.load(out/"reference.npz") as q:
        truth,dense,source,tri,clean,new,fg=(q[n] for n in ("truth","dense","source","trimap","clean","replacement","foreground"))
    tri=tri[:,:,3];source_actual,matte,cut,comp=[base.read_exr(out/n) for n in outputs[:4]]
    assert np.array_equal(source_actual,source)
    a=matte[:,:,0].astype(np.float64);assert np.array_equal(matte[:,:,0],matte[:,:,1]) and np.array_equal(matte[:,:,1],matte[:,:,2])
    assert np.all(a[tri==0]==0) and np.all(a[tri==1]==1)
    maxerr=lambda a,b:float(np.max(np.abs(a.astype(np.float64)-b)))
    dense_error=maxerr(a,dense);assert dense_error<.005,dense_error
    physical_max=maxerr(a,truth);physical_rms=float(np.sqrt(np.mean((a-truth)**2)))
    # This is a real-texture case: report its measured physical error,
    # don't substitute the easily solved constant-color synthetic result.
    assert abs(physical_rms-prep["dense_vs_truth_rms"])<.005
    alpha_file=list(out.glob("alpha-*.png"));assert len(alpha_file)==1
    raw=subprocess.run(["ffmpeg","-v","error","-i",str(alpha_file[0]),"-frames:v","1","-f","rawvideo","-pix_fmt","rgba64le","-"],check=True,capture_output=True).stdout
    alpha=np.frombuffer(raw,"<u2").reshape(H,W,4)[:,:,3].astype(np.float64)/65535
    alpha_error=maxerr(alpha,a);assert alpha_error<2/65535+2e-6
    A=a[:,:,None];assoc=cut[:,:,:3].astype(np.float64);zero=a==0
    assert np.all(assoc[zero]==0)
    algebra=assoc+(1-A)*clean[:,:,:3]
    nz=~zero
    nzerr=maxerr(algebra[nz],source[nz,:3]);zeroerr=maxerr(algebra[zero],source[zero,:3])
    assert nzerr<3e-6 and np.all(np.abs(algebra[zero]-source[zero,:3])<=1e-5*np.maximum(1,np.maximum(np.abs(algebra[zero]),np.abs(source[zero,:3]))))
    recomposite_error=maxerr(comp[:,:,:3],assoc+(1-A)*new[:,:,:3]);assert recomposite_error<3e-6
    ideal=truth[:,:,None]*fg[:,:,:3]+(1-truth[:,:,None])*new[:,:,:3]
    visual(out,source_actual[:,:,:3],tri,a,comp[:,:,:3],ideal,new[:,:,:3],physical_max,physical_rms)
    report={**prep,"binary":binary.name,"actual_matte_vs_dense_max_error":dense_error,"actual_physical_alpha_max_error":physical_max,
      "actual_physical_alpha_rms":physical_rms,"matte_vs_png16_max_error":alpha_error,
      "known_plate_nonzero_alpha_recomposition_error":nzerr,"known_plate_zero_alpha_recomposition_error":zeroerr,
      "new_stock_background_recomposition_error":recomposite_error,"new_comp_vs_physical_ideal_max_error":maxerr(comp[:,:,:3],ideal),
      "new_comp_vs_physical_ideal_rms":float(np.sqrt(np.mean((comp[:,:,:3].astype(np.float64)-ideal)**2))),
      "file_sha256":{n:sha(out/n) for n in outputs if n!="proof.json"}|{alpha_file[0].name:sha(alpha_file[0])}}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if "sha256" not in k},indent=2))
if __name__=="__main__":
    pa=argparse.ArgumentParser();sub=pa.add_subparsers(dest="command",required=True)
    p=sub.add_parser("prepare");p.add_argument("prior",type=Path);p.add_argument("stock",type=Path);p.add_argument("out",type=Path)
    p=sub.add_parser("run");p.add_argument("binary",type=Path);p.add_argument("out",type=Path)
    a=pa.parse_args()
    if a.command=="prepare":prepare(a.prior.resolve(),a.stock.resolve(),a.out.resolve())
    else:run(a.binary.resolve(),a.out.resolve())

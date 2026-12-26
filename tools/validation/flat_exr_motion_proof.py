#!/usr/bin/env python3
"""OpenEXR SDK-authored external vector/validity plate -> actual Kimo AOV render.

Usage: PYTHONPATH=<OpenEXR SDK+numpy> python3 flat_exr_motion_proof.py <kimo-mcp> <out>
The oracle is independent arithmetic on the authored signed normalized
canvas vectors. No inferred RGB movement or generated replacement output.
"""
import argparse, hashlib, json, os, sys
from pathlib import Path
import numpy as np
import OpenEXR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path);parser.add_argument("out",type=Path)
    args=parser.parse_args();out=args.out.resolve();out.mkdir(parents=True,exist_ok=True)
    files=["beauty-source.exr","motion-source.exr","raw-vector.exr","false-color.exr","speed-matte.exr","inverse-speed-matte.exr","motion.kimo.json","proof.json"]
    for name in files:
        if (out/name).exists():raise FileExistsError(out/name)
    h,w=36,64;y,x=np.indices((h,w))
    moving=(x<16)&(y>=5);static=(x>=16)&(x<32);invalid=(x>=32)&(x<48)
    alpha=np.where(x<32,.5,np.where(x<48,1.,0.)).astype(np.float32)
    rgb=np.stack([np.where(x<16,4.,0.),np.where(invalid,2.,0.),np.where(static,4.,0.)],axis=-1).astype(np.float32)
    head={"compression":OpenEXR.ZIP_COMPRESSION,"type":OpenEXR.scanlineimage}
    beauty={n:(rgb[:,:,i]*alpha).copy() for i,n in enumerate("RGB")};beauty["A"]=alpha.copy()
    OpenEXR.File(head,beauty).write(str(out/"beauty-source.exr"))
    dx=np.where(x<16,-.125,np.where(invalid,1e20,0.)).astype(np.float32)
    dy=np.where(x<16,-.125,np.where(invalid,-1e20,0.)).astype(np.float32)
    valid=(moving|static).astype(np.float32)
    raw={"velocity.U":dx,"velocity.V":dy,"match":valid,"coverage":alpha}
    OpenEXR.File(head,{n:v.copy() for n,v in raw.items()}).write(str(out/"motion-source.exr"))
    with OpenEXR.File(str(out/"motion-source.exr"),separate_channels=True) as f:
        for n,v in raw.items():
            assert np.array_equal(f.channels()[n].pixels.view(np.uint32),v.view(np.uint32)),n
    # Raw EXR is target-current reversed in Y-up normalized canvas. Convert
    # to current→target right/down native source px, only explicit hits.
    x_expected=np.where(valid==1,-dx*w,0.)
    y_expected=np.where(valid==1,dy*h,0.)
    expected=np.stack([x_expected,y_expected,valid],axis=-1)
    assert np.all(x[moving]+.5+x_expected[moving]<w) and np.all(y[moving]+.5+y_expected[moving]>=0)
    visual=np.stack([np.where(valid==1,.5+.5*x_expected/16,0.),
                     np.where(valid==1,.5+.5*y_expected/16,0.),valid],axis=-1)
    rate=np.hypot(x_expected,y_expected)*24
    keep=(valid==1)&(rate>=200)
    inverse=(valid==1)&(rate<200)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(args.binary.resolve()),timeout=120) as k:
        c=k.call;c("new_project",width=w,height=h,fps=24)
        c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
        asset=c("import_media",path=str(out/"beauty-source.exr"))["asset_id"]
        track=c("add_track")["track_id"]
        clip=c("add_clip",track_id=track,asset_id=asset,source_type="media",start=0,duration=1)["clip_id"]
        reply=c("attach_flat_exr_motion",clip_id=clip,path=str(out/"motion-source.exr"),xy_channels=["velocity.U","velocity.V"],
                validity_channel="match",coverage_channel="coverage",units="normalized_canvas",direction="target_to_current",
                y_axis="up",signed_interval_seconds=-1/24,beauty_alpha="associated")
        off=reply["required_frame_offset"];assert off==-1
        assert reply["validity_provenance"]=="external_declared_current_sample_correspondence"
        cases=[("motion_vector_extract",{"frame_offset":off,"display":0,"display_scale":16},"raw-vector.exr"),
               ("motion_vector_extract",{"frame_offset":off,"display":1,"display_scale":16},"false-color.exr"),
               ("motion_speed_matte",{"frame_offset":off,"speed":200,"feather":0,"invert":0},"speed-matte.exr"),
               ("motion_speed_matte",{"frame_offset":off,"speed":200,"feather":0,"invert":1},"inverse-speed-matte.exr")]
        for kind,params,n in cases:
            fx=c("add_effect",clip_id=clip,kind=kind,params=params)["effect_id"]
            if n=="raw-vector.exr":c("save_project",path=str(out/"motion.kimo.json"))
            r=c("render_float_exr",time=.5,path=str(out/n));assert not r["output_transform_applied"]
            c("remove_effect",clip_id=clip,effect_id=fx)
    assert json.loads((out/"motion.kimo.json").read_text())["kimo"]["schema_version"]==12
    def read(name):
        with OpenEXR.File(str(out/name),separate_channels=True) as f:
            return np.stack([f.channels()[n].pixels for n in "RGBA"],axis=-1)
    proof={}
    for n,want in [
        ("raw-vector.exr",expected),("false-color.exr",visual),
        ("speed-matte.exr",rgb*alpha[:,:,None]*keep[:,:,None]),
        ("inverse-speed-matte.exr",rgb*alpha[:,:,None]*inverse[:,:,None])
    ]:
        actual=read(n)
        error=float(np.max(np.abs(actual[:,:,:3]-want)))
        assert error<3e-5,(n,error)
        assert np.all(actual[:,:,3]==1)
        proof[n]={"max_error":error,"pixels_checked":w*h}
    result={"sdk_version":OpenEXR.__version__,"binary":args.binary.name,"native_input_utility_bits_verified":True,
            "validity":"externally declared current-sample map, not recomputed occlusion","signed_interval_seconds":-1/24,
            "motion_test_pixel":{"canonical_dx":8,"canonical_dy":-4.5,"speed_px_per_s":float(np.hypot(8,4.5)*24)},
            "source_alpha":"associated HDR, fractional current coverage","moving_pixels":int(moving.sum()),"static_valid_pixels":int(static.sum()),
            "visible_invalid_pixels":int(((alpha>0)&(valid==0)).sum()),"checks":proof,
            "delivery_alpha":"opaque associated output; rendered validity channel remains independently exact",
            "file_sha256":{n:hashlib.sha256((out/n).read_bytes()).hexdigest() for n in files if n!="proof.json"}}
    (out/"proof.json").write_text(json.dumps(result,indent=2)+"\n")
    print(json.dumps(result,indent=2))
if __name__=="__main__":main()

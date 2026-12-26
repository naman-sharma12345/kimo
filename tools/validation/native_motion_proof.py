#!/usr/bin/env python3
"""Render a native geometry motion-vector proof through an actual Kimo MCP.

All stills and EXRs are from Kimo's source geometry and host effect. Readback
uses the official OpenEXR Python SDK when installed, else strict FFmpeg (a
partial decode is a hard failure). RGB in the vector EXR is signed data, not
color. See coverage EXR for current visibility.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess

from native_normals_proof import Kimo, FF, READBACK, signed_planes, setup

W, H = 512, 288
TIME, OFFSET = 1.0, 6.0

def scene(c):
    tr=setup(c,W,H)
    c("set_camera",cam_fov=52)
    objects=[
        {"kind":"plane","object_id":1,"size":[900,1,760],"pos":[0,105,190],
         "color":[.13,.16,.20],"rough":.9},
        {"kind":"sphere","object_id":11,"size":[54,54,54],"pos":[-100,0,0],
         "color":[.16,.72,.96],"rough":.28,"metal":.25,
         "keys":[{"t":0,"pos":[-220,-10,10]},{"t":2,"pos":[-20,8,10]}]},
        {"kind":"rbox","object_id":22,"size":[105,105,85],"round":14,
         "rot":[-18,26,15],"color":[.93,.37,.12],"rough":.3,"metal":.28,
         "keys":[{"t":0,"pos":[120,35,0]},{"t":2,"pos":[-30,-35,0]}]},
        {"kind":"capsule","object_id":33,"size":[28,100,28],"pos":[135,-5,15],
         "rot":[-6,0,28],"color":[.88,.75,.38],"rough":.28,"metal":.45,
         "keys":[{"t":0,"rot":[-6,-20,-15]},{"t":2,"rot":[-6,45,78]}]},
    ]
    return c("add_scene3d",track_id=tr,start=0,duration=2,config={
        "look":"studio","tonemap":"neutral","ssaa":2,"shadows":False,
        "ao":0,"dof":0,"env":.7,"ambient":[.13,.13,.16],
        "objects":objects,"lights":[
            {"kind":"directional","dir":[.55,.85,1],"color":[1,.93,.84],"intensity":2.1},
            {"kind":"directional","dir":[-.8,.15,.6],"color":[.57,.74,1],"intensity":.7},
            {"kind":"directional","dir":[.25,.5,-1],"color":[.96,.9,.82],"intensity":.45},
        ]
    })["clip_id"]

def write_exr(c,clip,kind,params,path,time=TIME):
    fx=c("add_effect",clip_id=clip,kind=kind,params=params)["effect_id"]
    report=c("render_float_exr",time=time,path=str(path))
    assert report["output_transform_applied"] is False
    c("remove_effect",clip_id=clip,effect_id=fx)

def motion_png(c,clip,kind,params,path):
    fx=c("add_effect",clip_id=clip,kind=kind,params=params)["effect_id"]
    c("render_frame",time=TIME,path=str(path))
    c("remove_effect",clip_id=clip,effect_id=fx)

def oracle(c,out):
    tr=setup(c,64,64)
    c("set_camera",cam_fov=90)
    # The z=0 plane projects one scene unit to one pixel. At t=.5,
    # smoothstep=.5; at t=.75, smoothstep=.84375. Motion = (24,-12)*.34375.
    p=[[-27,-20,0],[18,-20,0],[18,24,0],[-27,24,0]]
    obj={"kind":"mesh","tris":[p[0]+p[1]+p[2],p[0]+p[2]+p[3]],
         "color":[.7,.3,.2],"keys":[{"t":0,"pos":[0,0,0]},
         {"t":1,"pos":[24,-12,0]}]}
    clip=c("add_scene3d",track_id=tr,start=0,duration=2,config={
        "look":"studio","ssaa":2,"shadows":False,"ao":0,"env":0,"objects":[obj]
    })["clip_id"]
    write_exr(c,clip,"motion_vector_extract",{"frame_offset":6,"display":0},
              out/"analytic-vector.exr",.5)
    # Same source, actual depth-only occluder moving into target sample.
    tr=setup(c,64,64)
    c("set_camera",cam_fov=90)
    # Full-screen target plate plus front holdout, outside at current and
    # across center at t=.75. Both labels may be equal; identity matters.
    bg={"kind":"mesh","object_id":7,"tris":[[-32,-32,0,32,-32,0,32,32,0],
         [-32,-32,0,32,32,0,-32,32,0]]}
    fg={"kind":"mesh","object_id":7,"holdout":True,
        "tris":[[-9,-9,-8,9,-9,-8,9,9,-8],[-9,-9,-8,9,9,-8,-9,9,-8]],
        "keys":[{"t":.5,"pos":[-40,0,0]},{"t":.75,"pos":[0,0,0]}]}
    clip=c("add_scene3d",track_id=tr,start=0,duration=2,config={
        "look":"studio","ssaa":2,"shadows":False,"ao":0,"env":0,"objects":[bg,fg]
    })["clip_id"]
    write_exr(c,clip,"motion_vector_extract",{"frame_offset":6,"display":0},
              out/"analytic-occlusion.exr",.5)
    a=signed_planes(out/"analytic-vector.exr",64,64)
    got=[float(v[33*64+40]) for v in a[:3]]
    expect=[8.25,-4.125,1.]
    assert max(abs(x-y) for x,y in zip(got,expect))<3e-4,(got,expect)
    b=signed_planes(out/"analytic-occlusion.exr",64,64)
    blocked=[float(v[32*64+32]) for v in b[:3]]
    visible=[float(v[32*64+52]) for v in b[:3]]
    assert blocked==[0.,0.,0.] and visible==[0.,0.,1.],(blocked,visible)
    return {"analytic_expected_xy_valid":expect,"analytic_measured_xy_valid":got,
            "analytic_target_occluded_xy_valid":blocked,"analytic_target_visible_static_xy_valid":visible}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("binary",type=Path); ap.add_argument("output",type=Path)
    a=ap.parse_args();out=a.output.resolve();out.mkdir(parents=True,exist_ok=True)
    files=["beauty.png","target-beauty.png","motion-visualization.png","speed-matte.png",
           "signed-motion.exr","coverage.exr","analytic-vector.exr","analytic-occlusion.exr",
           "comparison.png","scene.kimo.json","proof.json","README.txt"]
    for name in files:
        if (out/name).exists():raise FileExistsError(out/name)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(a.binary.resolve()),timeout=120) as k:
        c=k.call;clip=scene(c)
        c("save_project",path=str(out/"scene.kimo.json"))
        c("render_frame",time=TIME,path=str(out/"beauty.png"))
        c("render_frame",time=TIME+OFFSET/24.,path=str(out/"target-beauty.png"))
        write_exr(c,clip,"motion_vector_extract",{"frame_offset":OFFSET,"display":0},
                  out/"signed-motion.exr")
        write_exr(c,clip,"3d_channel_extract",{"channel":4,"black_point":0,
                  "white_point":1,"antialias":0,"clamp_output":1},out/"coverage.exr")
        motion_png(c,clip,"motion_vector_extract",{"frame_offset":OFFSET,
                   "display":1,"display_scale":40},out/"motion-visualization.png")
        motion_png(c,clip,"motion_speed_matte",{"frame_offset":OFFSET,"speed":60,
                   "feather":15},out/"speed-matte.png")
        proof=oracle(c,out)

    x,y,v,_=signed_planes(out/"signed-motion.exr",W,H)
    cv=signed_planes(out/"coverage.exr",W,H)[0]
    hits=valid=invalid=bg=moving=static=0; extremes=[math.inf,-math.inf,math.inf,-math.inf]
    for dx,dy,verified,coverage in zip(x,y,v,cv):
        assert coverage in (0.,1.) and verified in (0.,1.)
        assert all(math.isfinite(n) for n in (dx,dy,verified))
        if not coverage:
            bg+=1;assert (dx,dy,verified)==(0.,0.,0.);continue
        hits+=1
        if not verified:
            invalid+=1;assert (dx,dy)==(0.,0.);continue
        valid+=1
        if math.hypot(dx,dy)>.05:moving+=1
        else:static+=1
        extremes[0]=min(extremes[0],dx);extremes[1]=max(extremes[1],dx)
        extremes[2]=min(extremes[2],dy);extremes[3]=max(extremes[3],dy)
    assert hits>W*H*.1 and valid>1000 and moving>1000 and static>100 and invalid>0
    assert extremes[0]<-5 and extremes[1]>5,extremes
    subprocess.run(FF+sum([["-i",str(out/n)] for n in
        ["beauty.png","target-beauty.png","motion-visualization.png","speed-matte.png"]],[])
        +["-filter_complex","xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0",
          "-frames:v","1",str(out/"comparison.png")],check=True,timeout=120)
    proof.update(readback_method=READBACK,resolution=[W,H],timeline_reference_seconds=TIME,
        timeline_offset_frames=OFFSET,current_visible_hits=hits,verified_target_points=valid,
        visible_invalid_target_points=invalid,background_points=bg,moving_verified_points=moving,
        static_verified_points=static,signed_dx_dy_extrema_pixels=extremes,
        vector_channels="R=dx pixels right, G=dy pixels down, B=verified target validity",
        sha256={n:hashlib.sha256((out/n).read_bytes()).hexdigest() for n in files
                if n.endswith((".exr",".png",".json")) and n!="proof.json"})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n",encoding="utf-8")
    (out/"README.txt").write_text(
        "Kimo native geometry correspondence proof. All panels are actual engine stills.\n"
        "Comparison: top left, current beauty at 1s; top right, target beauty 6 frames later; "
        "bottom left, false-color displacement/validity; bottom right, projected-speed matte.\n"
        "signed-motion.exr is signed data (+X right, +Y down, B=actual target visibility). "
        "coverage.exr identifies current geometry independently. EXR alpha is opaque delivery alpha, "
        "not a hit indicator. Invalid correspondences carry zero XY and B.\n"
        "Analytic plates independently verify known +8.25,-4.125 px displacement, and hidden "
        "target correspondence is invalid even when visible at the current instant.\n"
        "This is a proof of the registered native rigid-geometry feature, not external motion flow, "
        "deep or deforming geometry support, or a competitor performance comparison.\n",
        encoding="utf-8")
    print(json.dumps(proof,indent=2))

if __name__=="__main__":main()

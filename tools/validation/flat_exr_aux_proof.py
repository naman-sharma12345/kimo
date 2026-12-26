#!/usr/bin/env python3
"""Independent OpenEXR SDK-authored flat plate → actual Kimo typed effects.

Usage: PYTHONPATH=<OpenEXR SDK + numpy> python3 flat_exr_aux_proof.py <kimo-mcp> <out>
No guessed RGB depth, external renderer invocation, or generated beauty patch.
The RGBA and auxiliary fixtures are written by the official SDK; all
consumer outputs are actual Kimo engine renders, read back through the SDK.
"""
import argparse
import hashlib
import json
import os
import sys
from pathlib import Path

import numpy as np
import OpenEXR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo

W,H=64,36
def pixel(path,x,y):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        c=f.channels()
        return [float(c[n].pixels[y,x]) for n in "RGBA"]

def check(got,expected):
    assert max(abs(a-b) for a,b in zip(got,expected)) < 3e-5,(got,expected)

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path);p.add_argument("out",type=Path)
    a=p.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    names=["beauty-source.exr","aux-source.exr","depth-matte.exr","normal-matte.exr",
           "signed-normal.exr","raw-z.exr","coverage.exr","attached.kimo.json","proof.json"]
    for n in names:
        if (out/n).exists():raise FileExistsError(out/n)
    x=np.broadcast_to(np.arange(W),(H,W))
    alpha=np.where(x<32,.5,np.where(x<48,1.,0.)).astype(np.float32)
    red=np.where(x<16,4.,0.).astype(np.float32)
    blue=np.where((x>=16)&(x<32),4.,0.).astype(np.float32)
    green=np.where((x>=32)&(x<48),2.,0.).astype(np.float32)
    z=np.where(x<16,2.,np.where(x<32,8.,np.where(x<48,20.,np.inf))).astype(np.float32)
    nx=np.where((x>=16)&(x<32),1.,0.).astype(np.float32)
    ny=np.where((x>=32)&(x<48),1.,0.).astype(np.float32)
    nz=np.where(x<16,-1.,0.).astype(np.float32)
    head={"compression":OpenEXR.ZIP_COMPRESSION,"type":OpenEXR.scanlineimage}
    with OpenEXR.File(head,{"R":red,"G":green,"B":blue,"A":alpha}) as f:
        f.write(str(out/"beauty-source.exr"))
    with OpenEXR.File(head,{"Z":z,"Coverage":alpha,"N.X":nx,"N.Y":ny,"N.Z":nz}) as f:
        f.write(str(out/"aux-source.exr"))
    with OpenEXR.File(str(out/"aux-source.exr"),separate_channels=True) as f:
        c=f.channels()
        assert np.array_equal(c["Coverage"].pixels,alpha)
        assert np.array_equal(c["Z"].pixels,z)
        assert np.array_equal(c["N.Z"].pixels,nz)

    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(a.binary.resolve()),timeout=120) as k:
        c=k.call
        c("new_project",width=W,height=H,fps=24)
        c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,
                                       "working_gamut":0,"tone_map":False,"gamut_compress":False})
        asset=c("import_media",path=str(out/"beauty-source.exr"))["asset_id"]
        tr=c("add_track")["track_id"]
        clip=c("add_clip",track_id=tr,asset_id=asset,source_type="media",start=0,duration=1)["clip_id"]
        c("attach_flat_exr_aux",clip_id=clip,path=str(out/"aux-source.exr"),part_index=0,
          depth_channel="Z",coverage_channel="Coverage",
          normal_channels=["N.X","N.Y","N.Z"],normal_axes="camera_right_down_away",
          beauty_alpha="straight",depth_convention="camera_axis_positive",depth_units="scene units")
        def apply(kind,params,n,save=False):
            fx=c("add_effect",clip_id=clip,kind=kind,params=params)["effect_id"]
            if save:c("save_project",path=str(out/"attached.kimo.json"))
            report=c("render_float_exr",time=.5,path=str(out/n))
            assert report["output_transform_applied"] is False
            c("remove_effect",clip_id=clip,effect_id=fx)
        apply("depth_matte",{"depth":5,"feather":0},"depth-matte.exr",True)
        apply("normal_direction_matte",{"polar":0,"cone_angle":10},"normal-matte.exr")
        apply("3d_channel_extract",{"channel":3,"black_point":.5,"white_point":1,"clamp_output":0},"signed-normal.exr")
        apply("3d_channel_extract",{"channel":0,"black_point":0,"white_point":1,"clamp_output":0},"raw-z.exr")
        apply("3d_channel_extract",{"channel":4,"black_point":0,"white_point":1,"clamp_output":0},"coverage.exr")

    # Opaque float delivery exports associated RGB on black (alpha is
    # delivery alpha); the raw coverage pass independently confirms coverage.
    cases=[("depth-matte.exr",8,[0,0,0,1]),("depth-matte.exr",24,[0,0,2,1]),
           ("depth-matte.exr",40,[0,2,0,1]),("normal-matte.exr",8,[2,0,0,1]),
           ("normal-matte.exr",24,[0,0,0,1]),("signed-normal.exr",8,[0,0,-1,1]),
           ("signed-normal.exr",24,[1,0,0,1]),("raw-z.exr",24,[8,8,8,1]),
           ("raw-z.exr",52,[0,0,0,1]),("coverage.exr",8,[.5,.5,.5,1]),
           ("coverage.exr",52,[0,0,0,1])]
    results=[]
    for n,x,want in cases:
        got=pixel(out/n,x,18);check(got,want)
        results.append({"file":n,"pixel":[x,18],"expected":want,"measured":got})
    proof={"sdk_version":OpenEXR.__version__,"actual_mcp_binary_name":a.binary.name,"source_sdk_authored":True,
           "source_semantics":"straight HDR RGBA, fractional alpha, explicit raw camera-axis Z and unit camera normals, +inf only zero coverage",
           "delivery_alpha":"opaque output alpha, independent raw coverage plane",
           "checks":results,"file_sha256":{n:hashlib.sha256((out/n).read_bytes()).hexdigest() for n in names if n!="proof.json"}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps(proof,indent=2))

if __name__=="__main__":main()

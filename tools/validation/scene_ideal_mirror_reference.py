#!/usr/bin/env python3
"""Native MCP / independent OpenEXR SDK proof of one ideal reflection.

Geometry and continuous closed BRDF oracle are independently authored.
No pre-rendered reflection, texture or image-space emulation.
"""
import argparse
import copy
import hashlib
import json
import math
import sys
from pathlib import Path

import numpy as np
import OpenEXR as exr

ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo, KimoError


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def vtx(p,n,t):
    return dict(position=p,normal=n,tangent=t,uv=[0,0])


def tilted():
    # Center Zray hits (0,0,4); mirror normal sends it to world +X.
    c=math.sqrt(.5)
    vs=[vtx([x,y,x],[c,0,-c],[c,0,c,-1]) for x,y in
        [(-.5,-.5),(.5,-.5),(.5,.5),(-.5,.5)]]
    return dict(kind="stream",stream=dict(vertices=vs,indices=[[0,2,1],[0,3,2]]))


def target():
    # Facing -X (toward the mirror). Outside the direct camera film gate.
    vs=[vtx([0,y,z],[-1,0,0],[0,0,1,1]) for z,y in
        [(-.5,-.5),(.5,-.5),(.5,.5),(-.5,.5)]]
    return dict(kind="stream",stream=dict(vertices=vs,indices=[[0,1,2],[0,2,3]]))


def straight(x1):
    vs=[vtx([x,y,0],[0,0,-1],[1,0,0,-1]) for x,y in
        [(-10.,-10.),(x1,-10.),(x1,10.),(-10.,10.)]]
    return dict(kind="stream",stream=dict(vertices=vs,indices=[[0,2,1],[0,3,2]]))


def mat(albedo,m,r):
    return dict(albedo=albedo,metallic=m,roughness=r,base=None,metal_rough=None,
                occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)


def node(source,material,x,z):
    return dict(source=source,material=material,
                world=[[1,0,0,x],[0,1,0,0],[0,0,1,z],[0,0,0,1]])


def args():
    scene=dict(sources=[tilted(),target()],
               nodes=[node(0,0,0.,4.),node(1,1,2.,4.)],
               materials=[mat([.9,.2,.9],0,.5),mat([.6,.3,.1],.5,.7),mat([0,0,0],0,.5)],
               lights=[],camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=.2,focal_length=1,near=.1))
    transport=dict(surfaces=[dict(kind="ideal_mirror",material=0,reflectance=[.5,.25,1.]),
                             dict(kind="emission",material=1,radiance=[8.,6.,1.])])
    return dict(scene=scene,width=9,height=9,gamut_id=0,reference_white_nits=100.,
                options=dict(ambient_irradiance=[0.,0.,0.],pixel_grid=1),transport=transport)


def rgba(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels(); h=f.header()
        assert set(c)==set("RGBA") and all(c[n].pixels.dtype==np.float32 for n in "RGBA")
        assert h["kimoAlphaMode"]=="associated"
        return np.stack([c[n].pixels.copy() for n in "RGBA"],axis=-1)


def view_oracle():
    # Point light exactly one scene unit from the reflected target. The
    # secondary view/light/normal coincide. Closed GGX D, correlated V,
    # Schlick F and glTF diffuse, then compute the actual delta throughput.
    albedo=np.array([.6,.3,.1]); f0=.04*.5+albedo*.5
    d=1/(math.pi*.7**4)
    brdf=.5*(1-f0)*albedo/math.pi+f0*d/4
    return brdf*np.array([4.,2.,1.])*np.array([.5,.25,1.])


def prove(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=120.) as k:
        def draw(name,a):
            a=dict(a,path=str(out/(name+".exr")))
            info=k.call("render_scene3d_linear_beauty",**a)
            pix=rgba(Path(a["path"]))
            assert np.all(np.isfinite(pix))
            q=pix[pix.shape[0]//2,pix.shape[1]//2]
            report[name]=dict(sha256=sha(Path(a["path"])),center=q.tolist(),stats=info["stats"])
            return q

        a=args()
        red=draw("emitter",a)
        assert np.array_equal(red,[4.,1.5,1.,1.])
        assert report["emitter"]["stats"]["mirror_emissive_hits"]>0
        assert report["emitter"]["stats"]["primary_emissive_hits"]==0

        blocked=copy.deepcopy(a)
        blocked["scene"]["nodes"].append(node(1,2,1.,4.))
        assert np.array_equal(draw("blocked",blocked),[0.,0.,0.,1.])

        opaque=copy.deepcopy(a)
        opaque["transport"]["surfaces"].pop()
        opaque["scene"]["lights"]=[dict(kind="point",position=[1.,0,4.],intensity=[4.,2.,1.],min_distance=.1)]
        got=draw("ordinary-secondary",opaque)
        # Center ray sees actual off-camera GGX target, not a screen texture.
        expected=view_oracle()
        err=float(np.max(np.abs(got[:3]-expected)))
        assert got[3]==1 and err<1e-6,(got,expected,err)
        report["secondary_ggx_reference"]=dict(rgb=expected.tolist(),max_absolute_error=err)

        # Actual unfiltered original HDR values on reflected escape. Use a
        # broad center longitude strip and a black periodic seam.
        map_path=out/"reflection-dome.exr"
        original=np.zeros((4,8,3),np.float32)
        original[:,3:5]=[8.,6.,4.]
        exr.File(dict(compression=exr.PIZ_COMPRESSION),
                 {n:np.ascontiguousarray(original[...,j]) for j,n in enumerate("RGB")}).write(str(map_path))
        pin=sha(map_path)
        dome=copy.deepcopy(a)
        dome["scene"]["sources"]=[straight(10.)]
        dome["scene"]["nodes"]=[node(0,0,0.,4.)]
        dome["transport"]["surfaces"]=[dict(kind="ideal_mirror",material=0,reflectance=[.5]*3)]
        dome["environment"]=dict(source_path=str(map_path),projection="cell_latlong_y_up",
                                 rotation_degrees=0.,polar_bins=4)
        dome["scene"]["camera"]["sensor_height"]=1.
        assert np.array_equal(draw("escape",dome),[4.,3.,2.,1.])
        turn=copy.deepcopy(dome)
        turn["environment"]["rotation_degrees"]=180.
        assert np.array_equal(draw("turned",turn),[0.,0.,0.,1.])

        aperture=copy.deepcopy(dome);aperture["width"]=1;aperture["height"]=1
        aperture["scene"]["sources"]=[straight(0.)]
        aperture["options"]["lens"]=dict(focus_distance=8.,aperture_radius=.8,samples=16)
        assert np.array_equal(draw("aperture",aperture),[2.,1.5,1.,.5])
        assert report["aperture"]["stats"]["mirror_rays"]==8
        assert report["aperture"]["stats"]["covered_subsamples"]==8

        negatives={}
        recursive=copy.deepcopy(a)
        recursive["transport"]["surfaces"][1]=dict(kind="ideal_mirror",material=1,reflectance=[1.,1.,1.])
        textured=copy.deepcopy(a)
        textured["scene"]["materials"][1]["base"]=dict(image=0,wrap_s="clamp",wrap_t="clamp",linear=True)
        for name,request,want in [("recursive",recursive,"recursive"),
                                  ("textured",textured,"untextured")]:
            dest=out/(name+".exr")
            try:
                draw(name,request)
            except KimoError as e:
                assert want in str(e),str(e)
                assert not dest.exists()
                negatives[name]=str(e)
            else:
                raise AssertionError(name+" unexpectedly accepted")
        report["refused"]=negatives
        assert sha(map_path)==pin
        report["environment_source_sha256"]=pin
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("--exe",type=Path,required=True)
    parser.add_argument("--out",type=Path,required=True)
    a=parser.parse_args()
    prove(a.exe.resolve(),a.out.resolve())

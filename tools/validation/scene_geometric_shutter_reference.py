#!/usr/bin/env python3
"""Independent planar coverage, light/shadow and final-cast proofs.

Actual native MCP renderer writes every EXR; ASWF SDK checks complete RGBA
buffers. The time/plane/radiance equations are authored independently of
Kimo's sampled animation and BVH implementation.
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

W,H,T=65,33,16


def sha(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f,'sha256').hexdigest()


def quad(x0,x1,y0,y1):
    vs=[dict(position=[x,y,0.],normal=[0,0,-1],uv=[0,0],tangent=[1,0,0,-1])
        for x,y in [(x0,y0),(x1,y0),(x1,y1),(x0,y1)]]
    return dict(kind='stream',stream=dict(vertices=vs,indices=[[0,2,1],[0,3,2]]))


def node(i,m,x,z):
    return dict(source=i,material=m,world=[[1,0,0,x],[0,1,0,0],[0,0,1,z],[0,0,0,1]])


def mat(rgb=(.6,.3,.1),metal=.5,rough=.7):
    return dict(albedo=list(rgb),metallic=metal,roughness=rough,base=None,metal_rough=None,
                occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)


def request(w,h):
    return dict(scene=dict(sources=[quad(-10,10,-10,10)],nodes=[node(0,0,0.,4.)],materials=[mat()],
                           lights=[],camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=1,focal_length=1,near=.1)),
                width=w,height=h,gamut_id=0,reference_white_nits=100.,
                animation={},shutter=dict(open_seconds=0.,close_seconds=1.,samples=T),
                options=dict(ambient_irradiance=[0.,0.,0.],pixel_grid=1))


def emission(i,rgb):
    return dict(kind='emission',material=i,radiance=list(rgb))


def floating(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels(); h=f.header()
        assert set(c)==set("RGBA") and all(c[n].pixels.dtype==np.float32 for n in "RGBA")
        assert h["kimoAlphaMode"]=="associated"
        pix=np.stack([c[n].pixels.copy() for n in "RGBA"],axis=-1)
        metadata={}
        for key in ("kimoCameraModel","kimoShutterOpenSeconds","kimoShutterCloseSeconds","kimoShutterSamples"):
            if key in h:
                v=h[key];metadata[key]=v.item() if isinstance(v,np.ndarray) else v
    return pix,metadata


def independently_authored_moving_coverage():
    count=np.zeros((H,W),np.uint16);closest_boundary=math.inf
    for i in range(T):
        t=(i+.5)/T
        center=-.81+1.74*t;eye=.1-.3*t
        for oy in (.25,.75):
            yy=4*(np.arange(H)[:,None]+oy-H/2)/H
            for ox in (.25,.75):
                xx=eye+4*(np.arange(W)[None,:]+ox-W/2)/H
                dx=np.abs(xx-center);dy=np.abs(yy)
                closest_boundary=min(closest_boundary,np.min(abs(dx-.37)),np.min(abs(dy-.45)))
                count+=(dx<.37)&(dy<.45)
    assert closest_boundary>1e-5
    rgba=(count[...,None].astype(np.float64)/(T*4)*np.array([12.,6.,3.,1.])).astype(np.float32)
    return rgba,closest_boundary,int(count.sum())


def shadow_reference():
    # Face n=view=-Z, light at (1.5,0,2.5), point distance sqrt(4.5).
    # Ray intersects moving caster z=3 at x=1.0. Last two (brighter) taps blocked.
    albedo=np.array([.6,.3,.1]);f0=.02+.5*albedo
    nl=1/math.sqrt(2);nh=math.sqrt((1+nl)/2);a2=.7**4
    d=a2/(math.pi*(nh*nh*(a2-1)+1)**2)
    v=.5/(nl+math.sqrt(nl*nl*(1-a2)+a2));f=f0+(1-f0)*(1-nh)**5
    return (.5*(1-f)*albedo/math.pi+f*d*v)*nl*np.array([3.,1.5,.75])/4.5


def prove(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=120.) as k:
        def draw(name,a,static=False):
            path=out/(name+".exr")
            request=dict(a,path=str(path))
            info=k.call("render_scene3d_linear_beauty" if static else "render_scene3d_shutter_beauty",**request)
            pixels,meta=floating(path)
            assert np.all(np.isfinite(pixels))
            if not static: assert meta["kimoCameraModel"]=="geometric_box_shutter"
            report[name]={"sha256":sha(path),"metadata":meta,"stats":info["stats"],"size":list(pixels.shape[:2])}
            if not static:
                for key in ("planned_rays","tap_times_seconds","samples_per_pixel","compiled_triangle_samples"):
                    report[name][key]=info[key]
            return pixels

        a=request(W,H)
        a["scene"]["sources"]=[quad(-.37,.37,-.45,.45)]
        a["transport"]=dict(surfaces=[emission(0,[12,6,3])])
        a["animation"]=dict(nodes=[dict(node=0,translation=dict(times=[0,1],values=[[-.81,0,4],[.93,0,4]]))],
                            camera=dict(eye=dict(times=[0,1],values=[[.1,0,0],[-.2,0,0]])))
        a["options"]["pixel_grid"]=2
        got=draw("motion",a)
        truth,margin,hits=independently_authored_moving_coverage()
        assert np.array_equal(got.view("u4"),truth.view("u4"))
        assert report["motion"]["stats"]["covered_subsamples"]==hits
        report["motion"]["independent_full_pixel_words"]=int(truth.size)
        report["motion"]["source_boundary_margin_scene_units"]=float(margin)
        report["motion"]["exact_words"]=int(got.size)
        report["motion"]["partial_coverage_pixels"]=int(np.sum((got[...,3]>0)&(got[...,3]<1)))
        middle=copy.deepcopy(a)
        middle.pop("shutter");middle.pop("animation")
        middle["scene"]["nodes"]=[node(0,0,.06,4.)]
        middle["scene"]["camera"]["eye"]=[-.05,0.,0.]
        draw("center-instant",middle,static=True)

        # Independently invert each actual quaternion-rotated plane pose
        # analytically; no sampling helper authors the expected coverage.
        rw,rh,rt=13,9,8
        rotated=request(rw,rh);rotated["shutter"]["samples"]=rt
        rotated["scene"]["sources"]=[quad(-.87,.87,-.23,.23)]
        rotated["transport"]=dict(surfaces=[emission(0,[3,7,11])])
        qc=math.sqrt(.5)
        rotated["animation"]=dict(nodes=[dict(node=0,
            translation=dict(times=[0.],values=[[0.,0.,4.]]),
            rotation=dict(times=[0.,1.],values=[[1.,0.,0.,0.],[qc,0.,0.,qc]]))])
        got_rotation=draw("quaternion-rotation",rotated)
        px=4*(np.arange(rw)[None,:]+.5-rw/2)/rh
        py=4*(np.arange(rh)[:,None]+.5-rh/2)/rh
        counts=np.zeros((rh,rw),np.uint8)
        margin=math.inf
        for i in range(rt):
            angle=math.pi*.5*(i+.5)/rt
            lx=px*math.cos(angle)+py*math.sin(angle)
            ly=-px*math.sin(angle)+py*math.cos(angle)
            margin=min(margin,np.min(abs(abs(lx)-.87)),np.min(abs(abs(ly)-.23)))
            counts+=(abs(lx)<.87)&(abs(ly)<.23)
        ref_rotation=(counts[...,None].astype(np.float64)/rt*np.array([3.,7.,11.,1.])).astype(np.float32)
        assert np.array_equal(got_rotation.view("u4"),ref_rotation.view("u4"))
        assert margin>1e-4
        report["quaternion-rotation"].update(exact_words=int(ref_rotation.size),
            source_boundary_margin_scene_units=float(margin),partial_pixels=int(np.sum((counts>0)&(counts<rt))))

        b=request(1,1);b["shutter"]["samples"]=4
        b["scene"]["sources"].append(quad(-.12,.12,-.2,.2))
        b["scene"]["nodes"].append(node(1,0,.6,3.))
        b["scene"]["lights"]=[dict(kind="point",position=[1.5,0.,2.5],intensity=[4.,2.,1.],min_distance=.01)]
        b["animation"]=dict(nodes=[dict(node=1,translation=dict(times=[0,1],values=[[.6,0,3],[1.1,0,3]]))],
                            lights=[dict(light=0,intensity=dict(times=[0,1],values=[[4,2,1],[12,6,3]]))])
        p=draw("moving-caster",b)[0,0]
        ref=shadow_reference()
        err=float(np.max(abs(p[:3]-ref)))
        assert err<1e-7 and p[3]==1.
        assert report["moving-caster"]["stats"]["blocked_rays"]==2
        assert report["moving-caster"]["stats"]["shadow_rays"]==4
        report["moving-caster"].update(center=p.tolist(),independent_rgb=ref.tolist(),max_absolute_error=err)

        precision=request(1,1);precision["shutter"]["samples"]=2
        precision["scene"]["sources"]=[quad(-10,0,-10,10),quad(0,10,-10,10)]
        precision["scene"]["nodes"]=[node(0,0,0.,4.),node(1,1,0.,4.)]
        precision["scene"]["materials"]=[mat(),mat()]
        precision["transport"]=dict(surfaces=[emission(0,[1.00000004,0,0]),emission(1,[1.0000001,0,0])])
        precision["animation"]=dict(camera=dict(eye=dict(times=[0,1],values=[[-1,0,0],[1,0,0]])))
        p=draw("single-cast",precision)[0,0];wanted=np.float32((1.00000004+1.0000001)/2)
        rounded=np.float32((float(np.float32(1.00000004))+float(np.float32(1.0000001)))/2)
        assert p[0].view("u4")==wanted.view("u4")!=rounded.view("u4")
        report["single-cast"].update(native_bits=f"0x{int(p[0].view('u4')):08x}",
                                      double_rounded_bits=f"0x{int(rounded.view('u4')):08x}")
        original=sha(out/"motion.exr")
        invalid=copy.deepcopy(a);invalid["options"]["lens"]=dict(focus_distance=4,aperture_radius=0,samples=1)
        cases=[("lens",invalid,"unsupported_shutter")]
        invalid=copy.deepcopy(a);invalid["width"]=4096;invalid["height"]=4096;invalid["shutter"]["samples"]=64
        cases.append(("budget",invalid,"planned camera/light rays"))
        invalid=copy.deepcopy(a);invalid["animation"]["nodes"][0]["scale"]=dict(times=[0,1],values=[[1,1,1],[-1,1,1]])
        cases.append(("scale-cross",invalid,"sign crossings"))
        negatives={}
        for name,a2,word in cases:
            try: draw(name,a2)
            except KimoError as e:
                assert word in str(e),str(e);assert not (out/(name+".exr")).exists()
                negatives[name]=str(e)
            else:raise AssertionError(name+" unexpectedly rendered")
        # Registration of a resolved shutter must fail even if the caller
        # insists it is a scalar pinhole plate. The input remains untouched.
        path=out/"bad-registered.exr"
        try:
            k.call("render_scene3d_shadow_catcher",scene=a["scene"],width=W,height=H,gamut_id=0,
                   reference_white_nits=100.,path=str(path),plate=dict(path=str(out/"motion.exr"),
                   camera_registered=True,alpha_mode="associated"),
                   options=dict(receiver=dict(center=[0,0,4],normal=[0,0,-1],u_axis=[1,0,0],half_size=[10,10]),
                                ambient_irradiance=[1,1,1],pixel_grid=1))
        except KimoError as e:
            assert "pinhole" in str(e),str(e);assert not path.exists();negatives["registered"]=str(e)
        else:raise AssertionError("shutter registered as scalar pinhole")
        assert sha(out/"motion.exr")==original
        report["refused"]=negatives
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))


if __name__=="__main__":
    parser=argparse.ArgumentParser();parser.add_argument("--exe",type=Path,required=True);parser.add_argument("--out",type=Path,required=True)
    args=parser.parse_args();prove(args.exe.resolve(),args.out.resolve())

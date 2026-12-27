#!/usr/bin/env python3
"""Native MCP / ASWF SDK proof of bounded actual closed convex glass.

Independent optical equations and authored lossless exterior maps/geometry.
No screen distortion, simulated output images, or general GI claim.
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


def mat():
    return dict(albedo=[0.,0.,0.],metallic=0.,roughness=.5,base=None,metal_rough=None,
                occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)


def node(i,m,z):
    return dict(source=i,material=m,world=[[1,0,0,0],[0,1,0,0],[0,0,1,z],[0,0,0,1]])


def quad(x0,x1,y0,y1):
    vs=[dict(position=[x,y,0],normal=[0,0,-1],uv=[0,0],tangent=[1,0,0,-1])
        for x,y in [(x0,y0),(x1,y0),(x1,y1),(x0,y1)]]
    return dict(kind='stream',stream=dict(vertices=vs,indices=[[0,2,1],[0,3,2]]))


def request(size=(4.,4.,1.)):
    glass=dict(kind='closed_convex_dielectric',material=0,ior=1.5,
               absorption_per_scene_unit=[.2,.5,1.],max_segments=32,max_absolute_error=1e-6)
    scene=dict(sources=[dict(kind='primitive',primitive=dict(kind='cube',size=list(size),subdivisions=1))],
               nodes=[node(0,0,3.)],materials=[mat()],lights=[],
               camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=1,focal_length=1,near=.1))
    return dict(scene=scene,options=dict(ambient_irradiance=[0.,0.,0.],pixel_grid=1),
                transport=dict(surfaces=[glass]),width=1,height=1,gamut_id=0,reference_white_nits=100.)


def dome(path,a):
    exr.File(dict(compression=exr.PIZ_COMPRESSION),
             {ch:np.ascontiguousarray(a[...,j],dtype=np.float32) for j,ch in enumerate('RGB')}).write(str(path))
    return dict(source_path=str(path),projection='cell_latlong_y_up',rotation_degrees=0.,polar_bins=4)


def rgba(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();h=f.header()
        assert set(c)==set('RGBA') and all(c[n].pixels.dtype==np.float32 for n in 'RGBA')
        assert h['kimoAlphaMode']=='associated'
        assert h['kimoDielectricTransport']=='closed_convex_fresnel_beer_bounded'
        return np.stack([c[n].pixels.copy() for n in 'RGBA'],axis=-1)


def proof(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=120.) as k:
        def draw(name,a):
            path=out/(name+'.exr')
            info=k.call('render_scene3d_linear_beauty',**dict(a,path=str(path)))
            pixels=rgba(path);p=pixels[pixels.shape[0]//2,pixels.shape[1]//2]
            assert p[3]==1 and np.all(np.isfinite(pixels))
            bound=info['stats']['dielectric_max_omitted_radiance']
            assert bound<=a['transport']['surfaces'][0]['max_absolute_error']
            assert info['transport']['arbitrary_background_over'] is False
            report[name]=dict(actual_rgba=p.tolist(),sha256=sha(path),stats=info['stats'])
            return p

        a=request()
        front=np.array([4.,2.,1.]);rear=np.array([8.,5.,2.])
        image=np.zeros((4,8,3),np.float32);image[:,[3,4]]=front;image[:,[0,7]]=rear
        path=out/'distinct-front-rear.exr'
        a['environment']=dome(path,image);pin=sha(path)
        actual=draw('distinct-fresnel-beer',a)
        R=((1.5-1)/(1.5+1))**2;A=np.exp(-np.array([.2,.5,1.]))
        # Infinite slab series: odd exit count goes to rear, even to front.
        # Both media outside have n=1, so the eta^2 factors cancel.
        truth=R*front+(1-R)**2*A*(rear+R*A*front)/(1-(R*A)**2)
        error=float(np.max(abs(actual[:3]-truth)))
        bound=report['distinct-fresnel-beer']['stats']['dielectric_max_omitted_radiance']
        rounding=float(np.max(np.spacing(truth.astype(np.float32)))*.5)
        assert error<=bound+rounding+1e-12,(actual,truth,error,bound)
        report['distinct-fresnel-beer'].update(independent_infinite_rgb=truth.tolist(),
            max_absolute_error=error,half_float32_ulp=rounding,source_sha256=pin)
        assert sha(path)==pin

        b=request()
        theta=math.atan(1/3);ci=math.cos(theta);st=math.sin(theta)/1.5;ct=math.sqrt(1-st*st)
        x=2.5/3+st/ct+1/3;unrefracted=4.5/3
        b['scene']['camera']['pan']=math.degrees(theta)
        b['scene']['sources'].append(quad(x-.025,x+.025,-.12,.12));b['scene']['nodes'].append(node(1,1,4.5));b['scene']['materials'].append(mat())
        b['transport']['surfaces'].append(dict(kind='emission',material=1,radiance=[4.,2.,1.]))
        actual=draw('true-refracted-emitter',b)
        f=.5*(((ci-1.5*ct)/(ci+1.5*ct))**2+((1.5*ci-ct)/(1.5*ci+ct))**2)
        truth=np.array([4.,2.,1.])*(1-f)**2*np.exp(-np.array([.2,.5,1.])/ct)
        err=float(np.max(abs(actual[:3]-truth)))
        assert err<1e-6 and abs(x-unrefracted)>.1
        assert report['true-refracted-emitter']['stats']['primary_emissive_hits']==0
        report['true-refracted-emitter'].update(independent_rgb=truth.tolist(),max_absolute_error=err,
            refracted_x=x,unrefracted_x=unrefracted,emitter_half_width=.025)

        c=request((2.,4.,1.))
        c['scene']['camera'].update(eye=[-1.7,0.,0.],pan=45.)
        c['transport']['surfaces'][0].update(absorption_per_scene_unit=[0.,0.,0.],max_segments=64)
        uniform=np.empty((4,8,3),np.float32);uniform[:]=[2.,3.,4.]
        uniform_path=out/'uniform-tir.exr';c['environment']=dome(uniform_path,uniform)
        actual=draw('tir-uniform-energy',c)
        side_angle=90-math.degrees(math.asin(math.sin(math.pi/4)/1.5))
        critical=math.degrees(math.asin(1/1.5))
        assert side_angle>critical and report['tir-uniform-energy']['stats']['dielectric_tir_events']>0
        err=float(np.max(abs(actual[:3]-[2.,3.,4.])))
        assert err<=1.3e-6
        report['tir-uniform-energy'].update(max_absolute_energy_error=err,side_incidence_degrees=side_angle,critical_degrees=critical)

        negatives={}
        cap=copy.deepcopy(a);cap['transport']['surfaces'][0].update(max_segments=1,max_absolute_error=1e-12)
        open_=copy.deepcopy(a);open_['scene']['sources'][0]=quad(-1,1,-1,1)
        clipped=copy.deepcopy(a);clipped['scene']['camera']['near']=3.
        direct=copy.deepcopy(a);direct['scene']['lights']=[dict(kind='directional',travel_direction=[0,0,1],radiance=[1,1,1])]
        torus=copy.deepcopy(a);torus['scene']['sources'][0]=dict(kind='primitive',primitive=dict(kind='torus',major_radius=1,minor_radius=.3,radial_segments=12,tubular_segments=8))
        touching=copy.deepcopy(b);touching['scene']['nodes'][1]['world'][2][3]=3.0
        for name,request_,word in [('tail',cap,'remaining absolute HDR radiance bound'),
            ('open',open_,'closed convex'),('clipped',clipped,'near plane clips'),('direct',direct,'no direct'),
            ('nonconvex',torus,'genus-zero'),('intersecting',touching,'not strictly separated')]:
            try:draw(name,request_)
            except KimoError as e:
                assert word in str(e),str(e);assert not (out/(name+'.exr')).exists()
                negatives[name]=str(e)
            else:raise AssertionError(name+' unexpectedly accepted')
        report['refused']=negatives
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--exe',type=Path,required=True);parser.add_argument('--out',type=Path,required=True)
    a=parser.parse_args();proof(a.exe.resolve(),a.out.resolve())

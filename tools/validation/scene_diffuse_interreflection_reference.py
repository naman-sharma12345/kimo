#!/usr/bin/env python3
"""Independent native SDK proof of a single diffuse interreflection.

Real bounded geometry, analytic cosine-measure planar transport and native
secondary direct visibility. No screen-space reconstruction or general GI.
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
from mcp_client import Kimo,KimoError


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def quad(x0,x1,y0,y1,up=False):
    vs=[dict(position=[x,y,0.],normal=[0,0,1 if up else -1],uv=[0,0],tangent=[1,0,0,1 if up else -1])
        for x,y in [(x0,y0),(x1,y0),(x1,y1),(x0,y1)]]
    return dict(kind='stream',stream=dict(vertices=vs,indices=[[0,1,2],[0,2,3]] if up else [[0,2,1],[0,3,2]]))


def mat(albedo,metal,rough):
    return dict(albedo=albedo,metallic=metal,roughness=rough,base=None,metal_rough=None,occlusion=None,normal=None,
                ao_strength=1,normal_scale=1,double_sided=False)


def node(i,m,z):
    return dict(source=i,material=m,world=[[1,0,0,0],[0,1,0,0],[0,0,1,z],[0,0,0,1]])


def request():
    scene=dict(sources=[quad(-.001,.001,-.001,.001),quad(-1000.,1000.,-1000.,1000.,up=True)],
               nodes=[node(0,0,4.),node(1,1,2.)],
               materials=[mat([.8,.6,.4],0.,.5),mat([.6,.3,.1],.2,.85)],
               lights=[dict(kind='directional',travel_direction=[0,0,-1],radiance=[4.,2.,1.])],
               camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=1,focal_length=1,near=.1))
    return dict(scene=scene,options=dict(ambient_irradiance=[0,0,0],pixel_grid=1),width=1,height=1,
                gamut_id=0,reference_white_nits=100.,indirect=dict(kind='single_diffuse_interreflection',samples=1024))


def dome(path,front):
    a=np.zeros((4,8,3),np.float32)
    a[:,[3,4] if front else [0,7]]=[4.,2.,1.]
    exr.File(dict(compression=exr.PIZ_COMPRESSION),
             {ch:np.ascontiguousarray(a[...,i]) for i,ch in enumerate('RGB')}).write(str(path))
    return dict(source_path=str(path),rotation_degrees=0.,projection='cell_latlong_y_up',polar_bins=4)


def read_rgba(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();h=f.header()
        assert set(c)==set('RGBA') and all(v.pixels.dtype==np.float32 for v in c.values())
        assert h['kimoAlphaMode']=='associated'
        return np.stack([c[n].pixels.copy() for n in 'RGBA'],axis=-1)


def square_fraction(r,h):
    return np.where(r<=h,1.,np.where(r>=math.sqrt(2)*h,0.,1.-4/math.pi*np.arccos(np.clip(h/r,0.,1.))))


def reference(n):
    # Cosine integral with u=sin²(theta), angular fraction of actual finite
    # secondary square minus the tiny square that shadows its direct source.
    # Subdivide exact angular-transition coordinates to resolve endpoint cones.
    H,S,D=1000.,.001,2.
    cut=lambda r:r*r/(r*r+D*D)
    bounds=[0.,cut(S),cut(S*math.sqrt(2)),cut(H),cut(H*math.sqrt(2)),1.]
    total=np.zeros(3)
    for lo,hi in zip(bounds[:-1],bounds[1:]):
        u=lo+(hi-lo)*(np.arange(n)+.5)/n
        radius=D*np.sqrt(u/(1-u))
        fraction=square_fraction(radius,H)-square_fraction(radius,S)
        nv=np.sqrt(1-u);nh=np.sqrt((1+nv)/2);a2=.85**4
        fp=.04+.96*(1-nh)**5
        d=a2/(math.pi*(nh*nh*(a2-1)+1)**2)
        vis=.5/(np.sqrt(nv*nv*(1-a2)+a2)+nv)
        for j,(a,b,L) in enumerate(zip([.8,.6,.4],[.6,.3,.1],[4.,2.,1.])):
            f0=.04*.8+.2*b;fs=f0+(1-f0)*(1-nh)**5
            sec=(.8*(1-fs)*b/math.pi+fs*d*vis)*L
            total[j]+=float(np.mean((1-fp)*a*sec*fraction)*(hi-lo))
    return total


def prove(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=180.) as k:
        def draw(name,a):
            path=out/(name+'.exr')
            stats=k.call('render_scene3d_linear_beauty',**dict(a,path=str(path)))
            pixels=read_rgba(path)
            assert np.all(np.isfinite(pixels))
            p=pixels[pixels.shape[0]//2,pixels.shape[1]//2]
            report[name]=dict(sha256=sha(path),center=p.tolist(),stats=stats['stats'])
            return pixels

        a=request();direct=copy.deepcopy(a);direct.pop('indirect')
        assert np.array_equal(draw('primary-direct-only',direct)[0,0],[0.,0.,0.,1.])
        actual=draw('true-diffuse-bounce',a)[0,0]
        expected=reference(131072);coarse=reference(65536)
        assert np.max(abs(expected/coarse-1.))<1e-7
        error=float(np.max(abs(actual[:3]/expected-1.)))
        assert actual[3]==1. and error<.0006
        stats=report['true-diffuse-bounce']['stats']
        assert stats['indirect_rays']==stats['indirect_ordinary_hits']==stats['indirect_secondary_shadow_rays']==1024
        assert stats['blocked_rays']==0
        report['true-diffuse-bounce'].update(independent_continuous_rgb=expected.tolist(),max_relative_error=error)

        blocked=copy.deepcopy(a)
        blocked['scene']['sources'].append(quad(.01,100.,-100.,100.));blocked['scene']['nodes'].append(node(2,1,3.))
        b=draw('true-nearest-backface-blocker',blocked)[0,0]
        assert np.all(b[:3]<.65*actual[:3]) and np.all(b[:3]>.35*actual[:3]) and b[3]==1.
        stats=report['true-nearest-backface-blocker']['stats'];hits=stats['indirect_backface_blocks']
        assert 400<=hits<600 and stats['indirect_ordinary_hits']+hits==1024
        report['true-nearest-backface-blocker']['relative_to_unblocked']=(b[:3]/actual[:3]).tolist()

        h=copy.deepcopy(a);h['scene']['lights']=[];h['indirect']['samples']=256
        h['environment']=dome(out/'secondary-facing-dome.exr',False)
        p=draw('secondary-environment',h)[0,0]
        assert p[0]>0 and p[3]==1.
        stats=report['secondary-environment']['stats']
        assert stats['indirect_secondary_shadow_rays']==stats['environment_shadow_rays']>0
        base=copy.deepcopy(h);base.pop('indirect')
        assert np.array_equal(draw('environment-direct-backface',base)[0,0],[0.,0.,0.,1.])

        plain=dict(scene=dict(sources=[quad(-10,10,-10,10)],nodes=[node(0,0,4.)],
            materials=[mat([.8,.6,.4],0.,.5)],lights=[],camera=copy.deepcopy(a['scene']['camera'])),
            options=copy.deepcopy(a['options']),width=9,height=9,gamut_id=0,reference_white_nits=100.,
            environment=dome(out/'primary-facing-dome.exr',True))
        direct_rgba=draw('primary-environment',plain)
        plain['indirect']=dict(kind='single_diffuse_interreflection',samples=64)
        same=draw('primary-environment-plus-missing-bounces',plain)
        assert np.array_equal(direct_rgba.view('u4'),same.view('u4'))
        assert report['primary-environment-plus-missing-bounces']['stats']['indirect_misses']==81*64
        report['primary-environment-plus-missing-bounces']['exact_direct_words']=int(same.size)

        mesh=copy.deepcopy(a);mesh['scene']['lights']=[];mesh['indirect']['samples']=256
        mesh['scene']['sources'].append(quad(.8,1.2,-.2,.2));mesh['scene']['nodes'].append(node(2,2,3.))
        mesh['scene']['materials'].append(mat([0,0,0],0.,.5))
        mesh['transport']=dict(surfaces=[dict(kind='mesh_emitter',material=2,radiance=[16.,8.,4.],subdivisions=4)])
        p=draw('secondary-actual-mesh-emitter',mesh)[0,0]
        assert p[0]>0 and p[3]==1.
        stats=report['secondary-actual-mesh-emitter']['stats']
        assert stats['mesh_shadow_rays']==stats['indirect_secondary_shadow_rays']>0
        m=copy.deepcopy(mesh);m.pop('indirect')
        assert np.array_equal(draw('primary-mesh-backface',m)[0,0],[0.,0.,0.,1.])

        ambient=copy.deepcopy(a);ambient['options']['ambient_irradiance']=[.1,0,0]
        samples=copy.deepcopy(a);samples['indirect']['samples']=8
        textured=copy.deepcopy(a);textured['scene']['materials'][1]['base']=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=True)
        budget=copy.deepcopy(a);budget['width']=1024;budget['height']=1024
        mirror=copy.deepcopy(a);mirror['transport']=dict(surfaces=[dict(kind='ideal_mirror',material=0,reflectance=[1,1,1])])
        refused={}
        for name,req,word in [('ambient',ambient,'zero unoccluded ambient'),('samples',samples,'16/64/256/1024'),
                             ('texture',textured,'untextured'),('ray-budget',budget,'planned camera/light rays'),('mirror',mirror,'does not combine')]:
            try: draw(name,req)
            except KimoError as e:
                assert word in str(e),str(e);assert not (out/(name+'.exr')).exists();refused[name]=str(e)
            else:raise AssertionError(name+' unexpectedly accepted')
        report['refused']=refused
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();prove(a.exe.resolve(),a.out.resolve())

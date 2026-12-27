#!/usr/bin/env python3
"""Native MCP / independent ASWF SDK direct mesh emission verification.

Independent continuous projected surface-area GGX integral, actual native world
geometry and real finite endpoint visibility. No light inferred from pixels.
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


def mat(albedo,metal,rough):
    return dict(albedo=albedo,metallic=metal,roughness=rough,base=None,metal_rough=None,
                occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)


def quad(x0,x1,y0,y1,z=0.,up=False):
    vs=[dict(position=[x,y,z],normal=[0,0,1 if up else -1],uv=[0,0],tangent=[1,0,0,1 if up else -1])
        for x,y in [(x0,y0),(x1,y0),(x1,y1),(x0,y1)]]
    return dict(kind='stream',stream=dict(vertices=vs,indices=[[0,1,2],[0,2,3]] if up else [[0,2,1],[0,3,2]]))


def node(i,m,z,sx=1.,sy=1.):
    return dict(source=i,material=m,world=[[sx,0,0,0],[0,sy,0,0],[0,0,1,z],[0,0,0,1]])


def request():
    scene=dict(sources=[quad(-10,10,-10,10),quad(-1,1,-1,1,up=True)],
               nodes=[node(0,0,4.),node(1,1,2.,.75,.5)],
               materials=[mat([.6,.3,.1],.5,.6),mat([0.,0.,0.],0.,.5)],
               lights=[],camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=.3,focal_length=1.,near=.1))
    return dict(scene=scene,options=dict(ambient_irradiance=[0.,0.,0.],pixel_grid=1),width=9,height=9,
                gamut_id=0,reference_white_nits=100.,
                transport=dict(surfaces=[dict(kind='mesh_emitter',material=1,radiance=[50.,20.,10.],subdivisions=32)]))


def read_rgba(path):
    with exr.File(str(path),separate_channels=True) as q:
        c=q.channels();h=q.header()
        assert set(c)==set('RGBA') and all(c[k].pixels.dtype==np.float32 for k in 'RGBA')
        assert h['kimoAlphaMode']=='associated'
        return np.stack([c[k].pixels.copy() for k in 'RGBA'],axis=-1)


def reference(n):
    # Integral over independently sampled continuous rectangular world area.
    # Source and receiver normals oppose; projected cosines both equal D/r.
    hx,hy,D=.75,.5,2.
    x=hx*(2*(np.arange(n)+.5)/n-1);y=hy*(2*(np.arange(n)+.5)/n-1)
    square=D*D+x[None,:]**2+y[:,None]**2
    nl=D/np.sqrt(square);nh=np.sqrt((1+nl)/2)
    a2=.6**4;d=a2/(math.pi*(nh*nh*(a2-1)+1)**2)
    vis=.5/(nl+np.sqrt(nl*nl*(1-a2)+a2))
    out=[]
    for alb,L in zip([.6,.3,.1],[50.,20.,10.]):
        f0=.04*.5+.5*alb;f=f0+(1-f0)*(1-nh)**5
        brdf=.5*(1-f)*alb/math.pi+f*d*vis
        out.append(float(np.mean(brdf*L*nl*nl/square)*4*hx*hy))
    return np.array(out)


def combine_streams(a,b):
    a=copy.deepcopy(a)
    i=len(a['stream']['vertices'])
    a['stream']['vertices'].extend(b['stream']['vertices'])
    a['stream']['indices'].extend([[x+i for x in f] for f in b['stream']['indices']])
    return a


def prove(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=180.) as k:
        def draw(name,a):
            path=out/(name+'.exr')
            info=k.call('render_scene3d_linear_beauty',**dict(a,path=str(path)))
            actual=read_rgba(path);p=actual[actual.shape[0]//2,actual.shape[1]//2]
            assert np.all(np.isfinite(actual))
            report[name]=dict(sha256=sha(path),center=p.tolist(),stats=info['stats'])
            return actual

        a=request();got=draw('mesh-transformed',a)
        center=got[4,4]
        truth=reference(1024);coarse=reference(512)
        assert np.max(abs(truth/coarse-1))<2e-6
        error=float(np.max(abs(center[:3]/truth-1.)))
        assert center[3]==1 and error<.0004
        assert report['mesh-transformed']['stats']['mesh_emitter_samples']==2048
        assert report['mesh-transformed']['stats']['mesh_emitter_active_area']==1.5
        assert report['mesh-transformed']['stats']['mesh_blocked_rays']==0
        report['mesh-transformed'].update(independent_continuous_rgb=truth.tolist(),max_relative_error=error)

        authored=copy.deepcopy(a)
        authored['scene']['sources'][1]=quad(-.75,.75,-.5,.5,up=True)
        authored['scene']['nodes'][1]=node(1,1,2.)
        same=draw('mesh-world-authored',authored)
        assert np.array_equal(same.view('u4'),got.view('u4'))
        report['mesh-world-authored']['exact_rgba_words']=int(got.size)

        term=copy.deepcopy(authored);term['transport']['surfaces'][0]=dict(kind='emission',material=1,radiance=[50.,20.,10.])
        terminal=draw('emission-is-not-a-light',term)
        assert np.all(terminal[...,:3]==0.) and np.all(terminal[...,3]==1.)
        # Add a directional source angled past the actual mesh. Verify the
        # direct terms add rather than unexpectedly replacing the older path.
        direct=dict(kind='directional',travel_direction=[-1.,0.,1.],radiance=[2.,3.,4.])
        both=copy.deepcopy(authored);both['scene']['lights']=[direct]
        only=copy.deepcopy(term);only['scene']['lights']=[direct]
        plus=draw('mesh-plus-directional',both)
        delta=draw('directional-only',only)
        err=float(np.max(abs(plus[...,:3].astype('f8')-(same[...,:3].astype('f8')+delta[...,:3].astype('f8')))))
        assert err<2e-6 and delta[4,4,0]>0.
        report['mesh-plus-directional']['max_additivity_error']=err

        b=request();b['width']=b['height']=1
        b['transport']['surfaces'][0]['subdivisions']=8
        b['scene']['sources'][1]=quad(.8,1.2,-.2,.2,up=True)
        b['scene']['nodes'][1]=node(1,1,2.)
        unblocked=draw('finite-lit',b)
        blocked=copy.deepcopy(b)
        blocked['scene']['sources'][1]=combine_streams(b['scene']['sources'][1],quad(.35,.65,-.2,.2,z=1.,up=False))
        q=draw('same-emitter-blocker',blocked)
        assert np.array_equal(q[0,0],[0.,0.,0.,1.])
        stats=report['same-emitter-blocker']['stats']
        assert stats['mesh_shadow_rays']==stats['mesh_blocked_rays']==128
        beyond=copy.deepcopy(b)
        beyond['scene']['sources'][1]=combine_streams(b['scene']['sources'][1],quad(.35,.65,-.2,.2,z=-1.,up=False))
        q=draw('beyond-finite-endpoint',beyond)
        assert np.array_equal(q,unblocked)

        visible=copy.deepcopy(b)
        visible['scene']['sources'][1]=quad(-.75,.75,-.5,.5,up=False)
        q=draw('direct-visible-emitter',visible)
        assert np.array_equal(q[0,0],[50.,20.,10.,1.])
        assert report['direct-visible-emitter']['stats']['primary_mesh_emissive_hits']==1
        assert report['direct-visible-emitter']['stats']['mesh_shadow_rays']==0

        near=copy.deepcopy(a);near['scene']['nodes'][1]['world'][2][3]=3.99
        near['transport']['surfaces'][0]['subdivisions']=4
        sides=copy.deepcopy(a);sides['scene']['materials'][1]['double_sided']=True
        samples=copy.deepcopy(a);samples['scene']['sources'][1]=dict(kind='primitive',primitive=dict(kind='cube',size=[1.,1.,1.],subdivisions=4))
        rays=copy.deepcopy(a);rays['width']=640;rays['height']=480
        mirror=copy.deepcopy(a);mirror['transport']['surfaces'].append(dict(kind='ideal_mirror',material=0,reflectance=[1.,1.,1.]))
        refused={}
        for name,req,expected in [('near',near,'receiver too close'),('double-sided',sides,'one-sided'),
                                   ('sample-cap',samples,'max8192'),('ray-cap',rays,'planned camera/light rays'),
                                   ('combined-mirror',mirror,'does not combine')]:
            try:draw(name,req)
            except KimoError as e:
                assert expected in str(e),str(e);assert not (out/(name+'.exr')).exists();refused[name]=str(e)
            else:raise AssertionError(name+' unexpectedly accepted')
        report['refused']=refused
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();prove(a.exe.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""Independent analytical circular aperture/ASWF SDK proof for actual Kimo.

Run against the exact rebuilt native MCP. Native renderer creates every EXR;
this script only constructs analytic plane geometry and verifies all pixels.
No blur, depth inference, visual simulation or external compositing.
"""
import argparse, hashlib, json, math, sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
ROOT=Path(__file__).resolve().parents[2];sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo
N=33; FOCUS=4.; RADIUS=.8; EDGE=.13; SAMPLES=256

def sha(path):
    h=hashlib.sha256()
    with path.open('rb') as f:
        for block in iter(lambda:f.read(1<<20),b''):h.update(block)
    return h.hexdigest()
def quad(xmin,xmax):
    def v(x,y):return dict(position=[x,y,0],normal=[0,0,-1],uv=[0,0],tangent=[1,0,0,-1])
    return dict(kind='stream',stream=dict(vertices=[v(xmin,-10),v(xmax,-10),v(xmax,10),v(xmin,10)],indices=[[0,2,1],[0,3,2]]))
def node(source,material,z):return dict(source=source,material=material,world=[[1,0,0,0],[0,1,0,0],[0,0,1,z],[0,0,0,1]])
def material(rgb):return dict(albedo=rgb,metallic=0,roughness=.5,base=None,metal_rough=None,occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)
def scene(z,mixed):
    nodes=[node(0,0,z)]
    if mixed:nodes.append(node(1,1,4.))
    return dict(sources=[quad(-10,EDGE),quad(-10,10)],nodes=nodes,materials=[material([1,0,0]),material([0,1,0])],lights=[],camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=1,focal_length=1,near=.1))
def continuous(z):
    values=[]; R=RADIUS*abs(1-z/FOCUS)
    for x in range(N):
        X=z*(x+.5-N/2)/N
        u=(EDGE-X)/R if R else (math.inf if X<=EDGE else -math.inf)
        values.append(0. if u<=-1 else 1. if u>=1 else .5+(math.asin(u)+u*math.sqrt(1-u*u))/math.pi)
    return np.broadcast_to(np.asarray(values,np.float64),(N,N))
def image(path):
    with exr.File(str(path),separate_channels=True) as q:
        h=q.header();assert h['kimoAlphaMode']=='associated'
        # OpenEXR 3.5.5 clears its header dictionary when the File context
        # closes; snapshot required values while live. Custom F64 attributes
        # are one-element NumPy arrays in the official Python SDK.
        metadata={}
        for key in ('kimoCameraModel','kimoFocusDistanceSceneUnits','kimoApertureRadiusSceneUnits','kimoLensSamples'):
            if key in h:
                value=h[key]
                metadata[key]=value.item() if isinstance(value,np.ndarray) else value
        channels=q.channels();assert set(channels)==set('RGBA') and all(channels[k].pixels.dtype==np.float32 for k in 'RGBA')
        return np.stack([channels[k].pixels for k in 'RGBA'],axis=-1),metadata

def main():
    ap=argparse.ArgumentParser();ap.add_argument('--exe',required=True,type=Path);ap.add_argument('--out',required=True,type=Path);a=ap.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);exe=a.exe.resolve();proof={};native={}
    with Kimo(exe=str(exe),timeout=180) as k:
        for name,z,mixed,lens in [('near',2.,False,True),('focus',4.,False,True),('far',8.,False,True),('occluded',2.,True,True),('pinhole',4.,False,False)]:
            p=out/f'{name}.exr';opts=dict(ambient_irradiance=[math.pi]*3,pixel_grid=1)
            if lens:opts['lens']=dict(focus_distance=FOCUS,aperture_radius=RADIUS,samples=SAMPLES)
            result=k.call('render_scene3d_linear_beauty',scene=scene(z,mixed),options=opts,path=str(p),width=N,height=N,gamut_id=0,reference_white_nits=100)
            pixels,header=image(p);native[name]=pixels;assert pixels.shape==(N,N,4)
            assert result['stats']['primary_rays']==N*N*(SAMPLES if lens else 1)
            assert result['stats']['shadow_rays']==0
            if lens:
                assert header['kimoCameraModel']=='thin_lens_uniform_disk' and header['kimoFocusDistanceSceneUnits']==FOCUS and header['kimoApertureRadiusSceneUnits']==RADIUS and header['kimoLensSamples']==SAMPLES
            else:assert header['kimoCameraModel']=='pinhole'
            if not mixed:
                expected=continuous(z);err=float(np.max(np.abs(pixels[...,3]-expected)));assert err<.015,(name,err)
                assert np.array_equal(pixels[...,0],pixels[...,3]) and not pixels[...,1:3].any()
                proof[name]=dict(max_continuous_coverage_error=err,partial_pixels=int(((pixels[...,3]>0)&(pixels[...,3]<1)).sum()),sha256=sha(p))
            else:
                expected=native['near'][...,3];assert np.array_equal(pixels[...,0],expected) and np.array_equal(pixels[...,1],1-expected) and not pixels[...,2].any() and np.all(pixels[...,3]==1)
                proof[name]=dict(exact_occlusion_partition=True,sha256=sha(p))
    assert np.array_equal(native['focus'].view(np.uint32),native['pinhole'].view(np.uint32))
    report=dict(binary=str(exe),binary_sha256=sha(exe),sdk=exr.__version__,focus_plane_bit_exact=True,camera_rays_actual=True,proof=proof)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))
if __name__=='__main__':main()

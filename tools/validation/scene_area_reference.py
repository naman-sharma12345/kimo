#!/usr/bin/env python3
"""Independent rectangle irradiance / dense GGX vs actual native EXR SDK."""
import argparse,hashlib,json,math,sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
ROOT=Path(__file__).resolve().parents[2];sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo
HX,HY,D=1.5,.75,3.
def sha(path):
 h=hashlib.sha256()
 with path.open('rb') as f:
  for block in iter(lambda:f.read(1<<20),b''):h.update(block)
 return h.hexdigest()
def quad(x0,x1):
 def v(x,y):return dict(position=[x,y,0],normal=[0,0,-1],uv=[0,0],tangent=[1,0,0,-1])
 return dict(kind='stream',stream=dict(vertices=[v(x0,-10),v(x1,-10),v(x1,10),v(x0,10)],indices=[[0,2,1],[0,3,2]]))
def node(z):return dict(source=0,material=0,world=[[1,0,0,0],[0,1,0,0],[0,0,1,z],[0,0,0,1]])
def scene(blocker=False):
 return dict(sources=[quad(-10,0 if blocker else 10)],nodes=[node(2.5 if blocker else 4)],materials=[dict(albedo=[.6,.3,.1],metallic=.5,roughness=.6,base=None,metal_rough=None,occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)],lights=[],camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=1,focal_length=1,near=.1))
def light(rgb):return dict(center=[0,0,1],normal=[0,0,1],u_axis=[1,0,0],half_size=[HX,HY],radiance=rgb,samples_per_axis=32)
def rect(x0,x1,y0,y1,h=D):
 if x1<=x0 or y1<=y0:return 0.
 def e(a,b0,b1):
  q=math.hypot(h,a);return a/(2*q)*(math.atan(b1/q)-math.atan(b0/q))
 return e(x1,y0,y1)-e(x0,y0,y1)+e(y1,x0,x1)-e(y0,x0,x1)
def ggx():
 n=512; x=HX*(2*(np.arange(n)+.5)/n-1);y=HY*(2*(np.arange(n)+.5)/n-1);square=D**2+x[None,:]**2+y[:,None]**2;nl=D/np.sqrt(square);nh=np.sqrt((1+nl)/2);a2=.6**4;d=a2/(math.pi*(nh*nh*(a2-1)+1)**2);vis=.5/(nl+np.sqrt(nl*nl*(1-a2)+a2));out=[]
 for alb,L in zip([.6,.3,.1],[50.,20.,10.]):
  f0=.04*.5+.5*alb;f=f0+(1-f0)*(1-nh)**5;brdf=.5*(1-f)*alb/math.pi+f*d*vis;out.append(float(np.sum(brdf*L*(4*HX*HY/n**2)*nl*nl/square)))
 return np.asarray(out)
def pixels(p):
 with exr.File(str(p),separate_channels=True) as q:
  c=q.channels();assert set(c)==set('RGBA') and all(c[k].pixels.dtype==np.float32 for k in 'RGBA');return np.stack([c[k].pixels for k in 'RGBA'],axis=-1)
def main():
 ap=argparse.ArgumentParser();ap.add_argument('--exe',required=True,type=Path);ap.add_argument('--out',required=True,type=Path);a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);exe=a.exe.resolve();report={}
 with Kimo(exe=str(exe),timeout=180) as k:
  path=out/'area-beauty.exr';res=k.call('render_scene3d_linear_beauty',scene=scene(),options=dict(ambient_irradiance=[0,0,0],pixel_grid=1,area_lights=[light([50.,20.,10.])]),width=9,height=9,gamut_id=0,reference_white_nits=100,path=str(path))
  actual=pixels(path)[4,4];truth=ggx();err=float(np.max(abs(actual[:3]-truth)/truth));assert actual[3]==1 and err<.0003 and res['stats']['area_samples']==1024
  report['beauty']=dict(actual=actual.tolist(),independent_continuous_rgb=truth.tolist(),max_relative_error=err,sha256=sha(path))
  path=out/'area-transfer.exr';W,H=33,17;res=k.call('render_scene3d_shadow_catcher',scene=scene(True),options=dict(receiver=dict(center=[0,0,4],normal=[0,0,-1],u_axis=[1,0,0],half_size=[10,10]),ambient_irradiance=[1.,2.,.5],pixel_grid=1,area_lights=[light([3.,2.,4.])]),width=W,height=H,gamut_id=0,reference_white_nits=100,path=str(path))
  actual=pixels(path);assert np.all(actual[...,3]==1) and res['stats']['area_samples']==1024;expected=[]
  for x in range(W):
   px=4*(x+.5-W/2)/H;lo=-HX-px;hi=HX-px;total=rect(lo,hi,-HY,HY);visible=rect(max(lo,-2*px),hi,-HY,HY);m=np.asarray([1.,2.,.5]);e=np.asarray([3.,2.,4.]);expected.append((m+e*visible)/(m+e*total))
  error=float(np.max(abs(actual[H//2,:,:3]-np.asarray(expected))));assert error<.015
  report['shadow']=dict(max_continuous_weighted_transfer_error=error,sha256=sha(path),camera_model='pinhole')
 result=dict(binary=str(exe),binary_sha256=sha(exe),sdk=exr.__version__,proof=report);(out/'proof.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))
if __name__=='__main__':main()

"""Produce an original HDR-lit native CGI studio study, not photographic ground truth."""
import argparse, sys, json, math, hashlib
from pathlib import Path
import numpy as np
import OpenEXR as exr
from PIL import Image
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/"examples"))
from mcp_client import Kimo
def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()
def m(rgb,metal,r): return dict(albedo=rgb,metallic=metal,roughness=r,base=None,metal_rough=None,occlusion=None,normal=None,ao_strength=1.,normal_scale=1.,double_sided=False)
def mesh(): # smoothly curved cyclorama from floor to backdrop
    profile=[(-2.,-.92,0.)]+[(4.6+1.5*math.sin(t),-.92+1.5*(1.-math.cos(t)),t) for t in np.linspace(0.,math.pi/2.,21)]+[(6.1,7.,math.pi/2.)]
    vv=[];tt=[]
    for i,(z,y,t) in enumerate(profile):
        for x in [-12.,12.]:
            vv.append(dict(position=[x,y,z],normal=[0.,math.cos(t),-math.sin(t)],uv=[0.,0.],tangent=[1.,0.,0.,1.]))
        if i:
            a=2*i-2
            tt.extend([[a,a+2,a+1],[a+1,a+2,a+3]])
    return dict(kind="stream",stream=dict(vertices=vv,indices=tt))
def primitive(kind,**kw):return dict(kind="primitive",primitive=dict(kind=kind,**kw))
def world(x,y,z,rx,ry,rz,scale):
    rx,ry,rz=np.radians([rx,ry,rz]);cx,sx=np.cos(rx),np.sin(rx);cy,sy=np.cos(ry),np.sin(ry);cz,sz=np.cos(rz),np.sin(rz)
    R=np.array([[cz,-sz,0],[sz,cz,0],[0,0,1]])@np.array([[cy,0,sy],[0,1,0],[-sy,0,cy]])@np.array([[1,0,0],[0,cx,-sx],[0,sx,cx]])@np.diag(scale)
    W=np.eye(4);W[:3,:3]=R;W[:3,3]=[x,y,z];return W.tolist()
def node(s,m,W):return dict(source=s,material=m,world=W)
def main():
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--width',type=int,default=384);p.add_argument('--height',type=int,default=216);p.add_argument('--grid',type=int,default=1);a=p.parse_args()
    out=a.out.resolve();out.mkdir(exist_ok=False,parents=True)
    dome=np.zeros((16,32,3),np.float32)
    dome[2:6,9:12]=[9.,8.,6.5];dome[4:6,12:14]=[5.,5.,5.]
    dome[3:8,24:26]=[12.,3.8,.9];dome[7:10,18:19]=[2.,6.,9.]
    dome[1:3,15:18]=[.8,2.4,3.8]
    src=out/'strip-lights.exr'; exr.File(dict(compression=exr.ZIPS_COMPRESSION),{c:np.ascontiguousarray(dome[...,j]) for j,c in enumerate('RGB')}).write(str(src))
    ring=primitive('torus',major_radius=.80,minor_radius=.155,radial_segments=56,tubular_segments=20)
    orb=primitive('sphere',radius=1.,longitude_slices=48,latitude_slices=24)
    scene=dict(sources=[ring,orb,mesh()],
        nodes=[node(2,3,world(0,0,0,0,0,0,[1,1,1])),
               node(0,0,world(-.33,.10,4.20,75,15,-17,[1.12,1.02,1.])),
               node(0,1,world(.25,-.14,4.12,23,-12,30,[1.08,.85,.96])),
               node(1,2,world(.98,-.53,3.88,0,0,0,[.39,.39,.39])),
               node(1,1,world(-1.26,-.74,4.15,0,0,0,[.18,.18,.18]))],
        materials=[m([.024,.33,.38],.80,.31),m([.92,.51,.20],.90,.32),m([.28,.032,.032],.32,.35),m([.035,.047,.064],.06,.75)],
        lights=[],camera=dict(eye=[0,.21,0],pan=0,tilt=0,roll=180,sensor_height=.68,focal_length=1.,near=.1))
    dst=out/'studio.exr';args=dict(scene=scene,options=dict(ambient_irradiance=[.17,.21,.25],pixel_grid=a.grid),width=a.width,height=a.height,gamut_id=0,reference_white_nits=100.,path=str(dst),environment=dict(source_path=str(src),rotation_degrees=0.,polar_bins=16,projection='cell_latlong_y_up'))
    (out/'scene.json').write_text(json.dumps(args,indent=2))
    with Kimo(exe=str(a.exe.resolve()),timeout=300) as k: stats=k.call('render_scene3d_linear_beauty',**args)
    with exr.File(str(dst),separate_channels=True) as f:
        c=f.channels(); pix=np.stack([c[n].pixels.copy() for n in 'RGBA'],axis=-1)
    assert np.isfinite(pix).all() and np.min(pix)>=0 and np.all(pix[...,3]==1.)
    rgb=pix[...,:3].astype(float);v=rgb/(1.+rgb);v=np.where(v<=.0031308,v*12.92,1.055*v**(1/2.4)-.055)
    Image.fromarray(np.rint(255*v).astype('uint8')).save(out/'studio.png')
    report=dict(input=sha(src),exr=sha(dst),preview=sha(out/'studio.png'),binary=sha(a.exe),peak=float(np.max(rgb)),stats=stats['stats'],preview_transform="channel Reinhard + sRGB; EXR untouched",scene="original procedural CGI, authored dome, no stock plate")
    (out/'report.json').write_text(json.dumps(report,indent=2)); print(json.dumps(report,indent=2))
if __name__=='__main__':main()

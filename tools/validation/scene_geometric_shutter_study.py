"""Original CGI motion study using the actual native geometric shutter."""
import argparse,copy,hashlib,json,math,sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from scene_hdr_studio_study import m,mesh,primitive,world,node
from mcp_client import Kimo

def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def product(a,b):
    w,x,y,z=a;W,X,Y,Z=b
    return [w*W-x*X-y*Y-z*Z,w*X+x*W+y*Z-z*Y,w*Y-x*Z+y*W+z*X,w*Z+x*Y-y*X+z*W]
def quat(rx,ry,rz):
    x,y,z=[math.radians(a)/2 for a in (rx,ry,rz)]
    return product(product([math.cos(z),0,0,math.sin(z)],[math.cos(y),0,math.sin(y),0]),[math.cos(x),math.sin(x),0,0])
def preview(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels(); p=np.stack([c[k].pixels.copy() for k in "RGBA"],axis=-1)
    assert np.all(np.isfinite(p)) and np.all(p[...,3]==1.)
    v=p[...,:3].astype(float);v=v/(1+v)
    v=np.where(v<=.0031308,v*12.92,1.055*v**(1/2.4)-.055)
    return Image.fromarray(np.rint(v*255).astype('uint8')),float(p[...,:3].max())
def main():
    par=argparse.ArgumentParser();par.add_argument('--exe',required=True,type=Path);par.add_argument('--out',required=True,type=Path);par.add_argument('--width',type=int,default=240);par.add_argument('--height',type=int,default=135);par.add_argument('--samples',type=int,default=8);a=par.parse_args()
    out=a.out.resolve();out.mkdir(exist_ok=False,parents=True)
    ring=primitive('torus',major_radius=.70,minor_radius=.13,radial_segments=44,tubular_segments=16)
    sphere=primitive('sphere',radius=1.,longitude_slices=36,latitude_slices=18)
    static=world(-.42,.10,4.35,75,7,-17,[1.16,1.0,1.])
    A=[.60,.04,3.95];B=[-.12,-.08,3.97]
    ra=[18,-18,10];rb=[72,12,55];scale=[1.05,.85,1.]
    scene=dict(sources=[ring,sphere,mesh()],nodes=[
        node(2,3,world(0,0,0,0,0,0,[1,1,1])),
        node(0,0,static),
        node(0,1,world(*A,*ra,scale)),
        node(1,2,world(.98,-.53,3.88,0,0,0,[.39,.39,.39])),
        node(1,1,world(-1.26,-.74,4.15,0,0,0,[.18,.18,.18])),
    ],materials=[m([.024,.33,.38],.80,.33),m([.92,.51,.20],.90,.29),m([.28,.032,.032],.32,.35),m([.035,.047,.064],.06,.75)],
       lights=[dict(kind="point",position=[-2.,3.0,1.0],intensity=[58.,45.,30.],min_distance=.03),dict(kind="point",position=[2.5,1.4,3.0],intensity=[24.,40.,58.],min_distance=.03)],
       camera=dict(eye=[0,.21,0],pan=0,tilt=0,roll=180,sensor_height=.68,focal_length=1.,near=.1))
    animation=dict(nodes=[dict(node=2,translation=dict(times=[0.,1.],values=[A,B]),rotation=dict(times=[0.,1.],values=[quat(*ra),quat(*rb)]),scale=dict(times=[0.],values=[scale]))])
    # Static large solid-angle key for broad glossy response; keep planned
    # count low enough for a visual witness on a CPU, not a performance claim.
    area=dict(center=[-1.9,2.5,1.9],normal=[.40,-.55,.73],u_axis=[.87,.0,-.477],half_size=[1.1,.55],radiance=[2.5,2.9,3.8],samples_per_axis=2)
    # Make light basis orthonormal exactly enough to pass the native profile.
    n=np.array(area['normal']);n/=np.linalg.norm(n);u=np.array(area['u_axis']);u-=np.dot(u,n)*n;u/=np.linalg.norm(u);area['normal']=n.tolist();area['u_axis']=u.tolist()
    options=dict(ambient_irradiance=[.4,.45,.5],pixel_grid=1,area_lights=[area])
    args=dict(scene=scene,options=options,width=a.width,height=a.height,gamut_id=0,reference_white_nits=100.)
    shutter=dict(open_seconds=0.,close_seconds=1.,samples=a.samples)
    with Kimo(exe=str(a.exe.resolve()),timeout=300) as k:
        mid=k.call("sample_scene3d_animation",scene=scene,animation=animation,time=.5)
        # Sample command returns a static descriptor; independently this is
        # the exact midpoint snapshot, not a separately authored fake still.
        sampled=mid["scene"] if "scene" in mid else mid
        static_args=dict(args,scene=sampled,path=str(out/"instant.exr"))
        info_static=k.call("render_scene3d_linear_beauty",**static_args)
        actual_args=dict(args,animation=animation,shutter=shutter,path=str(out/"shutter.exr"))
        info=k.call("render_scene3d_shutter_beauty",**actual_args)
    (out/"scene.json").write_text(json.dumps(actual_args,indent=2))
    still,speak=preview(out/"instant.exr");blur,bpeak=preview(out/"shutter.exr")
    still.save(out/"instant.png");blur.save(out/"shutter.png")
    panel=Image.new("RGB",(1280,520),"#10161f");d=ImageDraw.Draw(panel)
    font_path=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    font=lambda n:ImageFont.truetype(str(font_path),n) if font_path.is_file() else ImageFont.load_default(size=n)
    d.text((32,20),"KIMO    /    ACTUAL NATIVE GEOMETRIC SHUTTER",font=font(31),fill="#eaf4f5")
    for x,im,title in [(32,still,"Instantaneous native camera sample"),(656,blur,f"Actual {a.samples}-tap geometric exposure")]:
        panel.paste(im.resize((592,333),Image.Resampling.LANCZOS),(x,86))
        d.text((x,435),title,font=font(23),fill="#68e2cb")
    d.text((32,480),"Original procedural study • Same geometry and lighting • Only display mapping applied to FLOAT32 EXRs",font=font(19),fill="#b4c0cc")
    panel.save(out/"motion-study-panel.png")
    report=dict(binary=sha(a.exe),static=sha(out/"instant.exr"),shutter=sha(out/"shutter.exr"),preview=sha(out/"motion-study-panel.png"),native_static_peak=speak,native_shutter_peak=bpeak,static_stats=info_static["stats"],shutter_stats=info["stats"],shutter_plan=info["planned_rays"],samples=a.samples)
    (out/"report.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))
if __name__=='__main__':main()

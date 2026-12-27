"""Original native CGI study lit only by authored finite mesh triangles plus a little ambient."""
import argparse,copy,hashlib,json,sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from scene_hdr_studio_study import m,mesh,primitive,world,node
from mcp_client import Kimo
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def polygon(center,target,coords):
    c=np.array(center,float);n=np.array(target,float)-c;n/=np.linalg.norm(n)
    u=np.cross([0.,1.,0.],n);u/=np.linalg.norm(u);v=np.cross(n,u)
    pts=[c+u*x+v*y for x,y in coords]
    vs=[dict(position=p.tolist(),normal=n.tolist(),uv=[0.,0.],tangent=[*u.tolist(),1.]) for p in pts]
    return dict(kind='stream',stream=dict(vertices=vs,indices=[[0,i,i+1] for i in range(1,len(vs)-1)]))
def preview(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();px=np.stack([c[n].pixels.copy() for n in 'RGBA'],axis=-1)
    assert np.all(np.isfinite(px))
    rgb=px[...,:3].astype(float);v=rgb/(1+rgb);v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
    return Image.fromarray(np.rint(v*255).astype('uint8')),float(rgb.max())
def run(exe,out,w,h):
    out.mkdir(exist_ok=False,parents=True)
    ring=primitive('torus',major_radius=.80,minor_radius=.155,radial_segments=44,tubular_segments=16)
    orb=primitive('sphere',radius=1.,longitude_slices=36,latitude_slices=18)
    sources=[ring,orb,mesh()]
    nodes=[node(2,3,world(0,0,0,0,0,0,[1,1,1])),
           node(0,0,world(-.33,.10,4.20,75,15,-17,[1.12,1.02,1.])),
           node(0,1,world(.25,-.14,4.12,23,-12,30,[1.08,.85,.96])),
           node(1,2,world(.98,-.53,3.88,0,0,0,[.39,.39,.39])),
           node(1,1,world(-1.26,-.74,4.15,0,0,0,[.18,.18,.18]))]
    mats=[m([.024,.33,.38],.80,.31),m([.92,.51,.20],.90,.27),m([.28,.032,.032],.32,.35),m([.035,.047,.064],.06,.75)]
    target=[0.,.05,4.2]
    emitters=[
        ([-2.4,2.4,1.9],[(-.95,-.55),(.93,-.55),(.5,.75),(-.7,.62)],[20.,15.,9.]),
        ([2.55,1.9,3.1],[(-.7,-.7),(.85,-.05),(-.2,.95)],[8.,20.,35.]),
        ([.1,3.05,2.5],[(-.8,-.25),(.8,-.25),(.55,.35),(-.25,.5),(-.85,.16)],[13.,15.,20.]),
    ]
    surfaces=[]
    for center,coords,radiance in emitters:
        mindex=len(mats);sindex=len(sources);mats.append(m([0.,0.,0.],0.,.5))
        sources.append(polygon(center,target,coords));nodes.append(node(sindex,mindex,world(0,0,0,0,0,0,[1,1,1])))
        surfaces.append(dict(kind='mesh_emitter',material=mindex,radiance=radiance,subdivisions=4))
    scene=dict(sources=sources,nodes=nodes,materials=mats,lights=[],camera=dict(eye=[0,.21,0],pan=0,tilt=0,roll=180,sensor_height=.68,focal_length=1.,near=.1))
    args=dict(scene=scene,options=dict(ambient_irradiance=[.12,.15,.18],pixel_grid=1),width=w,height=h,gamut_id=0,reference_white_nits=100.,transport=dict(surfaces=surfaces))
    base=copy.deepcopy(args)
    for r in base['transport']['surfaces']:r['kind']='emission';r.pop('subdivisions')
    with Kimo(exe=str(exe.resolve()),timeout=300) as k:
        base_res=k.call('render_scene3d_linear_beauty',**dict(base,path=str(out/'emission-only.exr')))
        result=k.call('render_scene3d_linear_beauty',**dict(args,path=str(out/'mesh-lit.exr')))
    p0,pk0=preview(out/'emission-only.exr');p1,pk1=preview(out/'mesh-lit.exr')
    p0.save(out/'emission-only.png');p1.save(out/'mesh-lit.png')
    panel=Image.new('RGB',(1440,570),'#10161f');d=ImageDraw.Draw(panel);fontpath=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf');font=lambda n:ImageFont.truetype(str(fontpath),n) if fontpath.is_file() else ImageFont.load_default(size=n)
    d.text((36,24),'KIMO  /  REAL LIGHT FROM NATIVE MESH GEOMETRY',font=font(34),fill='#eaf4f5')
    for x,im,label in [(36,p0,'Visible emission only; no direct mesh light'),(738,p1,'Actual projected mesh radiance + visibility')]:
        panel.paste(im.resize((666,375),Image.Resampling.LANCZOS),(x,84))
        d.text((x,478),label,font=font(23),fill='#68e2cb')
    d.text((36,535),'Original native geometry; same material and camera; only display mapping applied to raw FLOAT32 EXR.',font=font(19),fill='#b4c0cc')
    panel.save(out/'mesh-emitter-studio-panel.png')
    (out/'scene.json').write_text(json.dumps(args,indent=2))
    report=dict(binary=sha(exe),baseline=sha(out/'emission-only.exr'),mesh_lit=sha(out/'mesh-lit.exr'),panel=sha(out/'mesh-emitter-studio-panel.png'),peak_baseline=pk0,peak_lit=pk1,stats=result['stats'],baseline_stats=base_res['stats'])
    (out/'report.json').write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))
if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--width',type=int,default=192);p.add_argument('--height',type=int,default=108);a=p.parse_args();run(a.exe.resolve(),a.out.resolve(),a.width,a.height)

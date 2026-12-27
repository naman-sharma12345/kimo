"""Original convex glass wedge with actual emissive geometry and HDR escape."""
import argparse,copy,hashlib,json,math,sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def mat():return dict(albedo=[0,0,0],metallic=0,roughness=.5,base=None,metal_rough=None,occlusion=None,normal=None,ao_strength=1,normal_scale=1,double_sided=False)
def node(i,m,z):return dict(source=i,material=m,world=[[1,0,0,0],[0,1,0,0],[0,0,1,z],[0,0,0,1]])
def face(points,out):
    p=np.array(points,float);center=np.array(out,float);n=np.cross(p[1]-p[0],p[2]-p[0]);n/=np.linalg.norm(n)
    if np.dot(n,p.mean(axis=0)-center)<0:p=p[[0,3,2,1]];n=-n
    t=p[1]-p[0];t/=np.linalg.norm(t)
    vs=[dict(position=q.tolist(),normal=n.tolist(),uv=[0.,0.],tangent=[*t.tolist(),1.]) for q in p]
    return vs,[[0,1,2],[0,2,3]]
def wedge():
    # All vertices on exact dyadic planes. Explicit convex wedge with sloped front.
    pts=[[-.75,-.75,-.6875],[.75,-.75,-.3125],[.75,.75,-.3125],[-.75,.75,-.6875],
         [-.75,-.75,.5],[.75,-.75,.5],[.75,.75,.5],[-.75,.75,.5]]
    vs=[];ts=[]
    for f in [[0,1,2,3],[4,5,6,7],[0,4,7,3],[1,5,6,2],[0,1,5,4],[3,2,6,7]]:
        verts,tri=face([pts[i] for i in f],[0.,0.,0.])
        base=len(vs);vs.extend(verts);ts.extend([[base+i for i in z] for z in tri])
    return dict(kind='stream',stream=dict(vertices=vs,indices=ts))
def quad(x0,x1,y0,y1):
    vs=[dict(position=[x,y,0.],normal=[0,0,-1],uv=[0,0],tangent=[1,0,0,-1]) for x,y in [(x0,y0),(x1,y0),(x1,y1),(x0,y1)]]
    return dict(kind='stream',stream=dict(vertices=vs,indices=[[0,2,1],[0,3,2]]))
def preview(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels(); p=np.stack([c[k].pixels.copy() for k in 'RGBA'],axis=-1)
    assert np.all(np.isfinite(p))
    rgb=p[...,:3].astype(float);v=rgb/(1.+rgb);v=np.where(v<=.0031308,v*12.92,1.055*v**(1./2.4)-.055)
    return Image.fromarray(np.rint(255*v).astype('uint8')),float(rgb.max())
def run(exe,out,w,h):
    out.mkdir(parents=True,exist_ok=False)
    bg=np.zeros((16,32,3),np.float32);bg[:]=[.035,.055,.085]
    bg[3:9,10:14]=[9.,7.,4.5];bg[2:5,18:22]=[4.,7.5,10.];bg[6:13,29:31]=[5.,5.,5.]
    env=out/'studio-radiance.exr';exr.File(dict(compression=exr.PIZ_COMPRESSION),{ch:np.ascontiguousarray(bg[...,i]) for i,ch in enumerate('RGB')}).write(str(env))
    materials=[mat()];sources=[wedge()];nodes=[node(0,0,3.5)];roles=[dict(kind='closed_convex_dielectric',material=0,ior=1.48,absorption_per_scene_unit=[.28,.13,.08],max_segments=128,max_absolute_error=1e-4)]
    # Original geometry-only colored tile wall, all strictly behind glass.
    colors=[[.03,.18,.31],[.15,.27,.40],[1.4,.43,.075],[.68,.88,1.15],[.04,.42,.35],[.80,.12,.08]]
    for row in range(6):
        for col in range(10):
            x=-7.5+col*1.3;y=-3.9+row*1.3
            i=len(materials);materials.append(mat());sources.append(quad(x,x+1.3,y,y+1.3));nodes.append(node(i,i,6.0))
            color=colors[(col+2*row)%len(colors)];roles.append(dict(kind='emission',material=i,radiance=color))
    scene=dict(sources=sources,nodes=nodes,materials=materials,lights=[],
        camera=dict(eye=[2.13,-.31,0.],pan=math.degrees(math.atan2(-2.13,3.5)),tilt=-4.2,roll=2.3,sensor_height=.7,focal_length=1.,near=.1))
    args=dict(scene=scene,options=dict(ambient_irradiance=[0,0,0],pixel_grid=1),width=w,height=h,gamut_id=0,reference_white_nits=100.,environment=dict(source_path=str(env),projection='cell_latlong_y_up',rotation_degrees=0.,polar_bins=4),transport=dict(surfaces=roles))
    base=copy.deepcopy(args);base['scene']['nodes']=base['scene']['nodes'][1:];base['transport']['surfaces']=base['transport']['surfaces'][1:]
    with Kimo(exe=str(exe.resolve()),timeout=180.) as k:
        no=k.call('render_scene3d_linear_beauty',**dict(base,path=str(out/'no-glass.exr')))
        info=k.call('render_scene3d_linear_beauty',**dict(args,path=str(out/'glass.exr')))
    p0,pk0=preview(out/'no-glass.exr');p1,pk1=preview(out/'glass.exr')
    p0.save(out/'no-glass.png');p1.save(out/'glass.png')
    panel=Image.new('RGB',(1440,600),'#10161f');d=ImageDraw.Draw(panel);fontpath=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf');font=lambda n:ImageFont.truetype(str(fontpath),n) if fontpath.is_file() else ImageFont.load_default(size=n)
    d.text((36,24),'KIMO  /  REAL CONVEX DIELECTRIC REFRACTION',font=font(34),fill='#eaf4f5')
    for x,im,label in [(36,p0,'Native scene without the solid'),(738,p1,'Actual bounded Snell–Fresnel–Beer glass')]:
        panel.paste(im.resize((666,444),Image.Resampling.LANCZOS),(x,83))
        d.text((x,541),label,font=font(24),fill='#68e2cb')
    panel.save(out/'dielectric-studio-panel.png')
    (out/'scene.json').write_text(json.dumps(args,indent=2))
    report=dict(binary=sha(exe),glass=sha(out/'glass.exr'),no_glass=sha(out/'no-glass.exr'),panel=sha(out/'dielectric-studio-panel.png'),environment=sha(env),peak_glass=pk1,peak_baseline=pk0,stats=info['stats'])
    (out/'report.json').write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))
if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--width',type=int,default=360);p.add_argument('--height',type=int,default=240);a=p.parse_args();run(a.exe.resolve(),a.out.resolve(),a.width,a.height)

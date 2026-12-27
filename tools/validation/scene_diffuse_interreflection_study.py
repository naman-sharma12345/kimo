"""Original geometric Cornell-style room, real native direct vs one diffuse bounce."""
import argparse,hashlib,json,math,sys
from pathlib import Path
import OpenEXR as exr
import numpy as np
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def mat(rgb,rough=.85):
    return dict(albedo=rgb,metallic=0.,roughness=rough,base=None,metal_rough=None,occlusion=None,normal=None,ao_strength=1.,normal_scale=1.,double_sided=False)
def poly(points,inside):
    p=np.array(points,float);n=np.cross(p[1]-p[0],p[2]-p[0]);n/=np.linalg.norm(n)
    if np.dot(n,np.array(inside)-p.mean(0))<0:p=p[[0,3,2,1]];n=-n
    t=p[1]-p[0];t/=np.linalg.norm(t)
    return dict(kind="stream",stream=dict(vertices=[dict(position=q.tolist(),normal=n.tolist(),uv=[0.,0.],tangent=[*t.tolist(),1.]) for q in p],indices=[[0,1,2],[0,2,3]]))
def world(x,y,z,rot=0.):
    s,c=math.sin(math.radians(rot)),math.cos(math.radians(rot));return [[c,0,s,x],[0,1,0,y],[-s,0,c,z],[0,0,0,1]]
def read(path):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();p=np.stack([c[k].pixels.copy() for k in 'RGBA'],axis=-1)
    assert np.isfinite(p).all()
    v=p[...,:3].astype(float);v=v/(1+v)
    v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
    return p,Image.fromarray(np.rint(255*v).astype('uint8'))
def run(exe,out,w,h,samples):
    out.mkdir(parents=True,exist_ok=False)
    center=[0.,0.,4.]
    x,y,z0,z1=2.,1.4,2.,6.
    walls=[
        ([[-x,-y,z0],[-x,y,z0],[-x,y,z1],[-x,-y,z1]], [.76,.035,.025]),
        ([[x,-y,z0],[x,-y,z1],[x,y,z1],[x,y,z0]], [.035,.64,.10]),
        ([[-x,y,z0],[x,y,z0],[x,y,z1],[-x,y,z1]], [.71,.69,.66]),
        ([[-x,-y,z0],[-x,-y,z1],[x,-y,z1],[x,-y,z0]], [.71,.69,.66]),
        ([[-x,-y,z1],[-x,y,z1],[x,y,z1],[x,-y,z1]], [.73,.72,.70]),
    ]
    src=[];mats=[];nodes=[]
    for pts,c in walls:
        i=len(src);src.append(poly(pts,center));mats.append(mat(c));nodes.append(dict(source=i,material=i,world=world(0,0,0)))
    i=len(src);src.append(poly([[-.55,-1.27,3.15],[.55,-1.27,3.15],[.55,-1.27,4.35],[-.55,-1.27,4.35]],center))
    mats.append(mat([0.,0.,0.]));nodes.append(dict(source=i,material=i,world=world(0,0,0)))
    emitter=dict(kind='mesh_emitter',material=i,radiance=[18.,16.,14.],subdivisions=2)
    i=len(src);src.append(dict(kind='primitive',primitive=dict(kind='cube',size=[.9,1.1,.95],subdivisions=1)))
    mats.append(mat([.72,.71,.68],.78));nodes.append(dict(source=i,material=i,world=world(-.65,.85,4.55,19)))
    i=len(src);src.append(dict(kind='primitive',primitive=dict(kind='sphere',radius=.54,longitude_slices=24,latitude_slices=12)))
    mats.append(mat([.68,.70,.72],.7));nodes.append(dict(source=i,material=i,world=world(.67,.86,4.95)))
    scene=dict(sources=src,nodes=nodes,materials=mats,lights=[],camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=.80,focal_length=1.,near=.1))
    args=dict(scene=scene,options=dict(ambient_irradiance=[0.,0.,0.],pixel_grid=1),width=w,height=h,gamut_id=0,reference_white_nits=100.,transport=dict(surfaces=[emitter]))
    with Kimo(exe=str(exe.resolve()),timeout=300.) as k:
        r0=k.call('render_scene3d_linear_beauty',**dict(args,path=str(out/'direct.exr')))
        b=dict(args,indirect=dict(kind='single_diffuse_interreflection',samples=samples),path=str(out/'bounce.exr'))
        r1=k.call('render_scene3d_linear_beauty',**b)
    p0,i0=read(out/'direct.exr');p1,i1=read(out/'bounce.exr')
    assert np.array_equal(p0[...,3],p1[...,3])
    assert np.all(p1[...,:3]>=p0[...,:3]) # no loss or arbitrary grading
    delta=p1[...,:3].astype(float)-p0[...,:3].astype(float)
    i0.save(out/'direct.png');i1.save(out/'bounce.png')
    panel=Image.new('RGB',(1440,590),'#10161f');d=ImageDraw.Draw(panel);fontpath=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf');font=lambda n:ImageFont.truetype(str(fontpath),n) if fontpath.is_file() else ImageFont.load_default(size=n)
    d.text((36,24),'KIMO   /   TRUE DIFFUSE INTERREFLECTION',font=font(34),fill='#eaf4f5')
    for x,im,label in [(36,i0,'Native direct geometric mesh light'),(738,i1,f'Actual {samples}-direction single diffuse bounce')]:
        panel.paste(im.resize((666,416),Image.Resampling.LANCZOS),(x,84))
        d.text((x,515),label,font=font(23),fill='#68e2cb')
    d.text((36,560),'Same original room, camera and direct light; display mapping only. No ambient fill or screen reconstruction.',font=font(19),fill='#b4c0cc')
    panel.save(out/'indirect-studio-panel.png')
    (out/'scene.json').write_text(json.dumps(b,indent=2))
    report=dict(binary=sha(exe),direct=sha(out/'direct.exr'),bounce=sha(out/'bounce.exr'),panel=sha(out/'indirect-studio-panel.png'),peak_addition=float(delta.max()),mean_addition=delta.mean((0,1)).tolist(),changed_pixels=int(np.sum(np.any(delta>0,axis=-1))),stats=r1['stats'],direct_stats=r0['stats'],samples=samples)
    (out/'report.json').write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))
if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--width',type=int,default=96);p.add_argument('--height',type=int,default=60);p.add_argument('--samples',type=int,default=64);a=p.parse_args();run(a.exe.resolve(),a.out.resolve(),a.width,a.height,a.samples)

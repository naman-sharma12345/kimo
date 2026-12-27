"""Original, explicitly calibrated authored table plate and actual native CG.

The plate is procedural test photography geometry, not a captured stock shot.
No image-based depth or lighting reconstruction; only matched pinhole rays,
actual foreground, authored finite receiver holdout and native shadow rays.
"""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
from PIL import Image
from scene_hdr_studio_study import m, primitive, world, node
from scene_registered_composite_reference import camera_matrix, write_plate, read, Kimo


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def preview(p):
    rgb=np.maximum(p[...,:3].astype(float),0.)
    v=rgb/(1+rgb)
    v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
    return Image.fromarray(np.rint(v*255).astype('uint8'))


def light(center,target,half,radiance,samples):
    n=np.array(target,float)-np.array(center,float);n/=np.linalg.norm(n)
    u=np.cross([0.,1.,0.],n);u/=np.linalg.norm(u)
    return dict(center=center,normal=n.tolist(),u_axis=u.tolist(),half_size=half,radiance=radiance,samples_per_axis=samples)


def authored_plate(camera,w,h):
    """Explicit authored finite matte table at y=0 plus flat backdrop.
    The exact camera inverse determines the original pixel's painted grid.
    """
    y,x=np.mgrid[:h,:w]
    focal=h*camera['focal_length']/camera['sensor_height']
    directions=np.stack([(x+.5-w/2)/focal,(y+.5-h/2)/focal,np.ones_like(x)],axis=-1)@camera_matrix(camera).T
    eye=np.array(camera['eye'])
    den=directions[...,1]
    t=np.divide(-eye[1],den,out=np.zeros_like(den),where=den>0.)
    q=eye+directions*t[...,None]
    wx,wz=q[...,0],q[...,2]
    ground=(den>0)&(t>=camera['near'])&(abs(wx)<=8)&(wz>=1)&(wz<=16.)
    vignette=np.exp(-((x-w*.50)/(w*.76))**2-((y-h*.55)/(h*.94))**2)
    background=np.array([.085,.13,.19])[None,None,:]*(.65+.35*vignette[...,None])
    # Subdued physical table grid and warm registration line, not random
    # projected image depth. All are authored original plate RGB.
    falloff=.80+.28*np.exp(-((wx+.5)**2+(wz-4.8)**2)/12)
    grid=np.minimum(np.abs(np.mod(wx+.45,.9)-.45),np.abs(np.mod(wz+.45,.9)-.45))
    stripe=np.abs(wx+2.2)<.035
    grain=.018*np.sin(39.2*wx+12.6*wz)*np.sin(17.8*wz-9.1*wx)
    table=(falloff*(1.-.19*np.exp(-(grid/.016)**2))+grain)[...,None]*np.array([.39,.43,.49])
    table=np.where(stripe[...,None],np.array([.50,.35,.20]),table)
    rgb=np.where(ground[...,None],table,background)
    return np.concatenate([rgb,np.ones((h,w,1))],axis=-1).astype(np.float32)


def run(exe,out,w,h,grid):
    out.mkdir(parents=True,exist_ok=False)
    camera=dict(eye=[0.,-1.45,0.],pan=0.,tilt=-16.,roll=0.,sensor_height=.62,focal_length=1.15,near=.1)
    plate=authored_plate(camera,w,h)
    src=out/'authored-table.exr';registration=write_plate(src,plate)
    ring=primitive('torus',major_radius=.67,minor_radius=.145,radial_segments=40,tubular_segments=14)
    orb=primitive('sphere',radius=.36,longitude_slices=28,latitude_slices=14)
    scene=dict(
        sources=[ring,orb],
        materials=[m([.035,.36,.44],.76,.29),m([.95,.52,.18],.78,.31),m([.18,.045,.04],.24,.25)],
        nodes=[node(0,0,world(-.48,-.72,4.72,82.,18.,-18.,[1.08,1.,1.])),
               node(0,1,world(.28,-.64,4.96,78.,-27.,33.,[.91,1.04,.91])),
               node(1,2,world(1.10,-.33,4.54,0.,0.,0.,[1.,1.,1.]))],
        lights=[dict(kind='directional',travel_direction=[.32,1.,.35],radiance=[.44,.48,.61])],
        camera=camera)
    opts=dict(receiver=dict(center=[0.,0.,8.5],normal=[0.,-1.,0.],u_axis=[1.,0.,0.],half_size=[8.,7.5]),
              ambient_irradiance=[.23,.25,.30],pixel_grid=grid,
              area_lights=[light([-2.2,-3.2,2.5],[0.,-.4,4.8],[1.1,.68],[35.,26.,17.],4),
                           light([2.,-2.5,3.8],[0.,-.4,4.8],[.68,.50],[10.,21.,34.],2)])
    args=dict(scene=scene,options=opts,width=w,height=h,gamut_id=0,reference_white_nits=100.,plate=registration,path=str(out/'native-composite.exr'))
    with Kimo(exe=str(exe.resolve()),timeout=300.) as k:
        result=k.call('render_scene3d_registered_composite',**args)
    result_px=read(out/'native-composite.exr',final=True)
    assert np.array_equal(plate[...,3].view('u4'),result_px[...,3].view('u4'))
    unchanged=np.all(plate.view('u4')==result_px.view('u4'),axis=-1)
    stats=result['stats']
    assert stats['unchanged_pixels']==int(unchanged.sum())
    assert stats['foreground_subsamples']>0 and stats['receiver_blocked_rays']>0 and stats['receiver_holdout_subsamples']>0
    preview(plate).save(out/'authored-table.png')
    preview(result_px).save(out/'native-composite.png')
    (out/'scene.json').write_text(json.dumps(args,indent=2)+'\n')
    report=dict(binary_sha256=sha(exe),input_sha256=sha(src),output_sha256=sha(out/'native-composite.exr'),width=w,height=h,pixel_grid=grid,
                exact_unchanged_pixels=int(unchanged.sum()),changed_pixels=int((~unchanged).sum()),peak_native_rgb=float(result_px[...,:3].max()),
                preview_transform='Reinhard + sRGB display only',scene='original authored synthetic registered table plate, actual native static CGI; no photographed geometry inference',stats=stats)
    (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    p.add_argument('--width',type=int,default=176);p.add_argument('--height',type=int,default=110);p.add_argument('--grid',type=int,default=2)
    args=p.parse_args();run(args.exe.resolve(),args.out.resolve(),args.width,args.height,args.grid)

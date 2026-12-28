#!/usr/bin/env python3
"""True native heterogeneous participating-media geometry on licensed
real photographs; density and known terminal plane are artist authored,
not recovered atmosphere or scene depth."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont

from scene_registered_composite_stock import display
from scene_registered_lens_reference import calibration,apply
from scene_registered_volume_reference import authored,heterogeneous,verify_oracle,OracleGrid,rays,volume,C,FIRST
from scene_registered_sequence_reference import Kimo,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_sequence_stock import stock_frames
from scene_registered_cutout_reference import uv_quad, matrix
from scene_hdr_studio_study import primitive,world,node,m


def artist_density():
    nx,ny,nz=24,20,20
    z,y,x=np.mgrid[:nz,:ny,:nx];x=(x+.5)/nx*2-1;y=(y+.5)/ny*2-1;z=(z+.5)/nz*2-1
    rho=np.zeros_like(x)
    for cx,cy,cz,sx,sy,sz,strength in [(-.42,-.15,-.28,.38,.35,.48,.85),(-.08,-.12,.15,.44,.44,.40,1.1),
        (.35,.07,.02,.37,.36,.52,.9),(.05,.45,.25,.34,.25,.34,.45),(-.52,.30,.15,.29,.23,.3,.55)]:
        rho+=strength*np.exp(-((x-cx)**2/sx**2+(y-cy)**2/sy**2+(z-cz)**2/sz**2)*1.5)
    texture=.86+.14*np.sin(13*x+4*y+2*z)*np.cos(9*z-6*y)+.08*np.cos(23*x+17*y-8*z)
    rho=np.maximum(rho*texture-.085,0.)
    return volume([-1.85,-1.05,3.35],[1.85,.62,5.2],[nx,ny,nz],rho,
        [.5,.65,.8],[.72,.8,.86],[.006,.006,.008],.35,4)


def authored_art(src,digest,out,w,h,vol):
    # Native opaque teal sculpture, plus two static authored real blocker
    # sheets beyond the medium. The original photographed surface at the
    # terminal is held as known radiance, never painted as guessed geometry.
    ring=primitive('torus',major_radius=.48,minor_radius=.105,radial_segments=30,tubular_segments=10)
    hold=uv_quad((-.19,.19,-.7,.38))
    scenes=[ring,hold]
    nodes=[node(0,0,world(.13,-.27,4.22,67.,-21.,-11.,[.88]*3)),
           node(1,1,matrix(-.54,0.,5.35)),node(1,1,matrix(.36,0.,5.35))]
    mats=[m([.055,.32,.39],.60,.31),dict(mat(),albedo=[0,0,0],double_sided=True)]
    scene=dict(sources=scenes,nodes=nodes,materials=mats,
        lights=[dict(kind='directional',travel_direction=[.36,.06,-1.],radiance=[3.4,3.6,3.9]),
                dict(kind='point',position=[-1.5,-1.2,1.8],intensity=[10.,14.,20.],min_distance=.15)],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    options=dict(receiver=dict(center=[0,0,7.5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[6.,4.5]),
        pixel_grid=1,photo_terminal_contract='visible_frozen_radiance_terminal',real_holdout_nodes=[1,2])
    return apply(dict(scene=scene,animation={},volume=vol,options=options,shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out)),calibration(w,h))


def artwork(exe,stock,out):
    w,h=240,135;plates=stock_frames(stock,w,h)[1:2]
    src=out/'art-plate';manifest,digest=write_sequence(src,plates,first=0,rate=(25,1))
    vol=artist_density();a=authored_art(src,digest,out/'native-volume-art',w,h,vol)
    zero=copy.deepcopy(a);zero['volume']['density']=[0.]*len(vol['density']);zero['output_dir']=str(out/'art-control-no-medium')
    with Kimo(exe=str(exe),timeout=300.) as k:
        k.call(C,**zero);r=k.call(C,**a)
        pictures,replay=verify_package(k,r,out/'native-volume-art',plates,manifest,first=0,rate=(25,1))
    control=read(out/'art-control-no-medium'/fname(0),0,(25,1));art=pictures[0];plate=plates[0]
    d=unit_flat(rays(a,w,h));grid=OracleGrid(vol)
    start=.1*np.linalg.norm(rays(a,w,h).reshape(-1,3),axis=1)
    aa,bb,rho=grid.partition(np.zeros_like(d),d,start,4e9)
    mask=np.any((bb-aa)*rho>0,axis=1).reshape(h,w)
    # The torus lies strictly within the authored volume AABB. A camera
    # ray outside the entire box cannot shade the CGI either. Use the
    # independent full box path, not guessed matte coverage.
    nonbox=~np.any(bb>aa,axis=1).reshape(h,w)
    np.testing.assert_array_equal(art[nonbox].view('u4'),plate[nonbox].view('u4'))
    st=r['frame_stats'][0]['stats'];assert st['scattering_blocked_rays']>0 and st['virtual_surface_light_rays']>0
    diff=np.max(abs(art.astype(float)-control),axis=-1)
    assert (diff>.005).sum()>500
    return plate,control,art,dict(independent_nonbox_original_pixels=int(nonbox.sum()),independent_occupied_ray_pixels=int(mask.sum()),
        substantial_volume_change_pixels=int((diff>.005).sum()),native=st,timeline=replay)


def unit_flat(d):
    q=d.reshape(-1,3)
    return q/np.linalg.norm(q,axis=1)[:,None]


def panel(out,plate,control,art,witness,records,metrics):
    canvas=Image.new('RGB',(1420,1020),'#14232d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#f0f4f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,22,'KIMO   /   GEOMETRIC PARTICIPATING MEDIA',24,'#78dfcc')
    text(42,66,'Light moving through a real 3D density field',43)
    text(42,122,'Actual world voxel optical depths, physical single scattering, emission and geometric shadows.',23,'#aec6d2')
    pic(control,42,170,650,365);pic(art,728,170,650,365)
    text(42,548,'Actual native CGI, same photo, zero-density control',22)
    text(728,548,'Authored native heterogeneous participating medium',22)
    pic(plate,42,607,408,230);pic(witness,476,607,408,230)
    text(42,851,'Reviewed original aerial stock',21)
    text(476,851,'Independent physical light/volume witness',21)
    text(925,610,f"{metrics['native']['scattering_blocked_rays']:,}",42,'#78dfcc')
    text(925,671,'Actual geometric blocked scattering rays',21)
    text(925,720,f"{metrics['independent_nonbox_original_pixels']:,}",39,'#78dfcc')
    text(925,772,'Exterior original pixels bit-identical',20)
    text(42,927,'bellergy / CC0. Density, source radiance plane, blocker geometry and lights are authored, not recovered weather.',20,'#aec6d2')
    text(42,971,'Native FLOAT32 EXRs; display conversion/enlargement only. Single scattering, not inferred multiple scattering.',19)
    canvas.save(out/'native-heterogeneous-volume-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);source_sha=sha(stock)
    w,h=80,45;plates=stock_frames(stock,w,h)
    src=out/'reviewed-original';manifest,digest=write_sequence(src,plates,first=FIRST,rate=(25,1))
    v=heterogeneous();v['quadrature_samples']=4
    a=authored(src,digest,out/'native-stock-volume',w,h,v,geometry=True,lighting='mixed',grid=1,samples=1,rate=(25,1),calibrated=True)
    with Kimo(exe=str(exe),timeout=300.) as k:
        result=k.call(C,**a);pics,replay=verify_package(k,result,out/'native-stock-volume',plates,manifest,first=FIRST,rate=(25,1))
    records=verify_oracle(a,pics,plates,result)
    plate,control,art,metrics=artwork(exe,stock,out)
    assert sha(stock)==source_sha and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,stock_oracle=records,timeline=replay,artwork=metrics,
        authored_weather='explicit world density, known frozen photo plane and authored real/CG blocker proxies, not measured photo depth or weather')
    panel(out,plate,control,art,pics[1],records,metrics)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for name in ('exe','stock','out'):p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

"""Actual animated CGI + physically correlated shutter shadows on three
reviewed real CC0 stock video frames. Author defines photo-projection receiver
and camera, not measured water geometry or reconstructed photography shutter.
"""
import argparse
import copy
import json
import math
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from deep_paired_stock import STOCK_SHA
from scene_registered_sequence_reference import sha,write_sequence,verify_package,read,Kimo,fname,wordsha
from scene_hdr_studio_study import m,primitive,world,node
from scene_registered_composite_study import light
from scene_registered_composite_stock import display


def stock_frames(source,w,h):
    assert sha(source)==STOCK_SHA
    raw=subprocess.run(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(source),'-an',
        '-vf',f'scale={w}:{h}:flags=lanczos','-frames:v','3','-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],
        check=True,capture_output=True).stdout
    p=np.frombuffer(raw,dtype='<u2').reshape(3,h,w,3).astype(float)/65535.
    linear=np.where(p<=.04045,p/12.92,((p+.055)/1.055)**2.4).astype(np.float32)
    return [np.concatenate([f,np.ones((h,w,1),np.float32)],axis=-1) for f in linear]


def quat_product(a,b):
    w,x,y,z=a;t,u,v,s=b
    return [w*t-x*u-y*v-z*s,w*u+x*t+y*s-z*v,w*v-x*s+y*t+z*u,w*s+x*v-y*u+z*t]


def quat_euler(x,y,z):
    x,y,z=map(lambda t:math.radians(t)*.5,(x,y,z))
    qx=[math.cos(x),math.sin(x),0,0];qy=[math.cos(y),0,math.sin(y),0];qz=[math.cos(z),0,0,math.sin(z)]
    return quat_product(quat_product(qz,qy),qx)


def scene_args(source,digest,dest):
    ring=primitive('torus',major_radius=.63,minor_radius=.145,radial_segments=34,tubular_segments=12)
    orb=primitive('sphere',radius=.32,longitude_slices=22,latitude_slices=11)
    scene=dict(sources=[ring,orb],
        materials=[m([.035,.30,.35],.68,.31),m([.90,.51,.18],.73,.30),m([.22,.06,.045],.33,.25)],
        nodes=[node(0,0,world(.3,.43,4.4,74.,20.,-20.,[1.07,1.,1.])),
               node(0,1,world(1.10,.52,4.86,82.,-24.,27.,[1.,1.,1.])),
               node(1,2,world(1.99,1.06,4.40,0.,0.,0.,[1.,1.,1.]))],
        lights=[dict(kind='directional',travel_direction=[.28,.38,1.],radiance=[.7,.8,1.]),
                dict(kind='point',position=[3.,-.8,2.5],intensity=[10.,20.,33.],min_distance=.1)],
        camera=dict(eye=[0,0,0],pan=0.,tilt=0.,roll=0.,sensor_height=.70,focal_length=1.,near=.1))
    opts=dict(receiver=dict(center=[0.,1.03,7.],normal=[0.,0.,-1.],u_axis=[1.,0.,0.],half_size=[4.6,1.57]),
              pixel_grid=1,ambient_irradiance=[.21,.25,.32],
              area_lights=[light([-1.7,-2.0,1.7],[1.,.5,4.6],[1.,.7],[22.,19.,15.],2)])
    times=[-.04,.12]
    animation=dict(nodes=[dict(node=0,translation=dict(times=times,values=[[.05,.43,4.4],[1.35,.43,4.4]]),
                               rotation=dict(times=times,values=[quat_euler(74,20,-20.),quat_euler(80,-35,25.)]),
                               scale=dict(times=[0.],values=[[1.07,1.,1.]]))],
                   lights=[dict(light=0,radiance=dict(times=times,values=[[.55,.7,.9],[1.1,.87,1.25]]))])
    return dict(scene=scene,animation=animation,options=opts,registration='per_frame_frozen_pinhole',
                plate_directory=str(source),manifest_sha256=digest,
                shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=4),output_dir=str(dest))


def panel(out,plates,mid,blur,report):
    C=Image.new('RGB',(1440,1000),'#10161f');d=ImageDraw.Draw(C)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=25,c='#f0f5f8'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):
        C.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
        d.rectangle((x,y,x+w,y+h),outline='#2e4050',width=1)
    t(48,27,'KIMO   /   VFX LAB',24,'#68e2cb')
    t(48,67,'An editable native shot: actual shutter motion',44)
    t(48,128,'Three real CC0 camera frames  •  Native CGI/receiver shadows  •  Exact 25 fps shot and timeline',23,'#a4b5c6')
    d.line((48,176,1392,176),fill='#2e4050',width=2)
    pic(mid[1],48,198,656,369);pic(blur[1],736,198,656,369)
    t(48,581,'01   One native center sample',22);t(736,581,'02   Four actual geometry/light exposure taps',22)
    d.line((48,621,1392,621),fill='#2e4050',width=2)
    for i,p in enumerate(blur):
        x=48+i*260
        pic(p,x,650,242,136)
        t(x,799,f'Native exposure frame {i}',18)
    d.rounded_rectangle((841,643,1392,855),radius=12,fill='#182835')
    t(864,660,f"{report['timeline']['timeline_exact_bit_words']:,}",40,'#68e2cb')
    t(864,708,'FLOAT32 words matched in native timeline replay',19)
    t(864,747,f"{report['whole_shot']['planned_rays']:,} admitted camera/light work",19,'#a4b5c6')
    t(864,779,f"{report['blur_vs_midpoint_changed_pixels']:,} frame-pixels changed by exposure",19)
    t(864,813,'Verified output manifest + editable scene/key rails',18,'#a4b5c6')
    t(48,875,'Author-defined pinhole photo-projection receiver; actual native geometry, shadows and frame clock.',21)
    t(48,911,'bellergy / CC0 1.0. No recovered camera/sea geometry or subframe photographic reconstruction.',19,'#a4b5c6')
    d.line((48,948,1392,948),fill='#2e4050',width=2)
    t(48,962,'sRGB display clamp only; actual scene-linear FLOAT EXRs preserve HDR. No optical-flow or post-process blur.',18,'#a4b5c6')
    C.save(out/'native-registered-shot-stock-panel.png')


def run(exe,source,out,w,h):
    out.mkdir(parents=True,exist_ok=False)
    plates=stock_frames(source,w,h)
    folder=out/'reviewed-stock'
    manifest,digest=write_sequence(folder,plates,first=0,rate=(25,1))
    dest=out/'native-shutter'
    args=scene_args(folder,digest,dest)
    midargs=dict(args,output_dir=str(out/'native-midpoint'),shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1))
    with Kimo(exe=str(exe),timeout=300.) as k:
        shutter=k.call('render_scene3d_registered_composite_sequence',**args)
        # Reopen, exact SHA verify, ingest and render actual timeline at 25fps.
        images,timeline=verify_package(k,shutter,dest,plates,manifest,first=0,rate=(25,1),record_start=7)
        center=k.call('render_scene3d_registered_composite_sequence',**midargs)
    mids=[read(out/'native-midpoint'/fname(i),i,(25,1)) for i in range(3)]
    metrics=[]
    for i,(before,after,p) in enumerate(zip(mids,images,plates)):
        assert wordsha(before)==center['package']['frames'][i]['straight_rgba_f32le_sha256']
        assert np.array_equal(after[...,3],p[...,3])
        unchanged=np.all(after.view('u4')==p.view('u4'),axis=-1)
        diff=np.max(abs(after[...,:3].astype(float)-before[...,:3].astype(float)),axis=-1)
        st=shutter['frame_stats'][i]['stats']
        assert st['unchanged_pixels']==int(unchanged.sum()) and st['receiver_blocked_rays']>0
        assert (diff>1e-5).sum()>0
        metrics.append(dict(frame=i,exact_unchanged_stock_pixels=int(unchanged.sum()),exposure_changed_pixels=int((diff>1e-5).sum()),
                            exposure_max_abs=float(diff.max()),native_peak=float(after[...,:3].max()),stats=st))
        display(after).save(out/f'exposure-{i}.png')
        display(before).save(out/f'midpoint-{i}.png')
    report=dict(binary_sha256=sha(exe),stock_sha256=sha(source),stock_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        stock_source='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',credit='bellergy / CC0 1.0',
        registration_scope='authored finite front-facing image-projection receiver and matched static pinhole camera, not measured sea or camera geometry',
        stock_scope='three original decoded licensed video derivative frames, explicit rescale and declared sRGB inverse into scene-linear Rec.709',
        rate={'num':25,'den':1},resolution=[w,h],frame_metrics=metrics,timeline=timeline,
        blur_vs_midpoint_changed_pixels=sum(x['exposure_changed_pixels'] for x in metrics),
        whole_shot={key:shutter[key] for key in ['planned_rays','actual_traversal_work','compiled_triangle_samples','samples_per_pixel']},
        shutter_package=shutter['package'],midpoint_package=center['package'])
    panel(out,plates,mids,images,report)
    (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True);p.add_argument('--width',type=int,default=240);p.add_argument('--height',type=int,default=135)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve(),a.width,a.height)

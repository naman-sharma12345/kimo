"""Native CG/plate integration on a verified real CC0 aerial stock frame.

The stock RGB is a declared sRGB-code creative derivative, NOT a calibrated
camera/radiance measurement. Camera and finite image-proxy plane are authored,
not recovered sea depth/geometry. This is an explicitly controlled registered
photo-projection demonstration using native real CG and physical shadow links.
"""
import argparse
import copy
import hashlib
import json
from pathlib import Path

import numpy as np
from PIL import Image,ImageDraw,ImageFont

from deep_paired_stock import source_rgb, STOCK_SHA
from scene_hdr_studio_study import m, primitive, world, node
from scene_registered_composite_reference import write_plate, read, Kimo
from scene_registered_composite_study import light


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def display(px):
    # Fixed creative display clamp only: untouched stock codes return to the
    # same display interpretation. Raw HDR FLOAT EXRs remain untouched.
    v=np.clip(px[...,:3].astype(float),0.,1.)
    v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
    return Image.fromarray(np.rint(v*255).astype('uint8'))


def signed_difference(actual,other):
    return np.max(abs(actual[...,:3].astype(float)-other[...,:3].astype(float)),axis=-1)


def run(exe,source,out,grid):
    out.mkdir(exist_ok=False,parents=True)
    rgb=source_rgb(source)
    h,w=rgb.shape[:2]
    plate=np.concatenate([rgb,np.ones((h,w,1),np.float32)],axis=-1)
    plate_registration=write_plate(out/'source-registered.exr',plate)
    camera=dict(eye=[0,0,0],pan=0.,tilt=0.,roll=0.,sensor_height=.70,focal_length=1.,near=.1)
    ring=primitive('torus',major_radius=.63,minor_radius=.145,radial_segments=48,tubular_segments=16)
    orb=primitive('sphere',radius=.32,longitude_slices=30,latitude_slices=16)
    scene=dict(
        sources=[ring,orb],
        materials=[m([.032,.29,.34],.72,.30),m([.90,.53,.21],.78,.29),m([.22,.06,.045],.33,.24)],
        nodes=[
            node(0,0,world(.63,.43,4.4,74.,22.,-20.,[1.07,1.,1.])),
            node(0,1,world(1.24,.52,4.74,81.,-24.,27.,[1.04,1.,1.])),
            node(1,2,world(1.99,1.06,4.40,0.,0.,0.,[1.,1.,1.]))
        ],
        lights=[dict(kind='directional',travel_direction=[.28,.38,1.],radiance=[.65,.77,1.])],
        camera=camera)
    opts=dict(receiver=dict(center=[0.,1.03,7.],normal=[0.,0.,-1.],u_axis=[1.,0.,0.],half_size=[4.6,1.57]),
              pixel_grid=grid,ambient_irradiance=[.21,.25,.32],
              area_lights=[light([-1.7,-2.0,1.7],[1.,.5,4.6],[1.,.7],[22.,19.,15.],4),
                           light([3.2,-.8,2.3],[1.,.5,4.6],[.65,.48],[8.,16.,26.],2)])
    common=dict(scene=scene,options=opts,width=w,height=h,gamut_id=0,reference_white_nits=100.)
    args=dict(common,plate=plate_registration,path=str(out/'native-joint.exr'))
    beauty=copy.deepcopy(common)
    beauty['options'].pop('receiver')
    with Kimo(exe=str(exe.resolve()),timeout=300.) as k:
        r=k.call('render_scene3d_registered_composite',**args)
        br=k.call('render_scene3d_linear_beauty',**dict(beauty,path=str(out/'separate-beauty.exr')))
        tr=k.call('render_scene3d_shadow_catcher',**dict(common,path=str(out/'separate-transfer.exr')))
    joint=read(out/'native-joint.exr',final=True)
    b=read(out/'separate-beauty.exr');t=read(out/'separate-transfer.exr')
    wrong_rgb=b[...,:3].astype(float)+(1-b[...,3:4].astype(float))*plate[...,:3].astype(float)*t[...,:3].astype(float)
    wrong=np.concatenate([wrong_rgb.astype(np.float32),plate[...,3:]],axis=-1)
    wrongfile=out/'incorrect-independent-resolve.exr'
    write_plate(wrongfile,wrong,comments='Intentional wrong reference: independently resolved native beauty OVER independently resolved native shadowed stock. Not the Kimo joint output.')
    assert np.array_equal(joint[...,3].view('u4'),plate[...,3].view('u4'))
    same=np.all(joint.view('u4')==plate.view('u4'),axis=-1)
    st=r['stats']
    assert st['unchanged_pixels']==int(same.sum())
    assert st['foreground_subsamples']>0 and st['receiver_blocked_rays']>0
    diff=signed_difference(joint,wrong)
    ys,xs=np.unravel_index(np.argmax(diff),diff.shape)
    significant=int((diff>1e-5).sum())
    assert significant>0 and diff[ys,xs]>1e-4
    # Separate native outputs compose with a demonstrably wrong sequence of
    # resolutions. Save actual comparison for QA, not a replacement for joint.
    display(plate).save(out/'source.png')
    display(joint).save(out/'native-joint.png')
    display(wrong).save(out/'incorrect-independent-resolve.png')
    heat=np.clip(diff/max(float(diff.max()),1e-16),0,1)
    heat_rgb=np.stack([heat,np.sqrt(heat)*.50,np.sqrt(heat)*.10],axis=-1)
    Image.fromarray(np.rint(255*heat_rgb).astype('uint8')).save(out/'actual-difference-heatmap.png')
    report=dict(binary_sha256=sha(exe),stock_sha256=sha(source),source_frame=0,source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
                stock_credit='bellergy / CC0 1.0',stock_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
                stock_scope='real camera stock texture; no inferred sea surface, depth, physical sunlight or camera calibration. Author explicitly defines a static front-facing image-plane receiver over the lower region.',
                color_scope='fixed creative display-code to scene-linear Rec.709 basis using explicit sRGB inverse; not measured scene radiance',resolution=[w,h],grid=grid,
                source_exr_sha256=sha(out/'source-registered.exr'),native_exr_sha256=sha(out/'native-joint.exr'),
                wrong_reference_sha256=sha(wrongfile),unchanged_rgba_pixels=int(same.sum()),changed_pixels=int((~same).sum()),
                wrong_independent_resolve_max_abs=float(diff[ys,xs]),wrong_independent_resolve_pixels=significant,worst_pixel_xy=[int(xs),int(ys)],
                native_peak=float(joint[...,:3].max()),native_stats=st,separate_beauty_stats=br['stats'],separate_transfer_stats=tr['stats'])
    (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    (out/'scene.json').write_text(json.dumps(args,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--grid',type=int,default=2)
    args=p.parse_args();run(args.exe.resolve(),args.stock.resolve(),args.out.resolve(),args.grid)

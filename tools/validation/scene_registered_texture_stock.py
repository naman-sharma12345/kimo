#!/usr/bin/env python3
"""Reviewed TIFF16 native PBR maps travel with actual animated geometry over
three licensed CC0 camera video frames. Exact verified native timeline replay.
This authored photo-projection receiver is not recovered sea geometry.
"""
import argparse
import copy
import json
import math
from pathlib import Path

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from scene_registered_texture_reference import reviewed_tiff
from scene_registered_sequence_reference import Kimo,sha,write_sequence,verify_package,read,fname
from scene_registered_sequence_stock import stock_frames,scene_args
from scene_registered_composite_stock import display

W,H=240,135


def studio_maps(folder):
    folder.mkdir(parents=True,exist_ok=False)
    # Procedural original lookdev, not a pasted display-space screen decal.
    # Eight longitudinal enamel panels, gilded borders and fine tube bands.
    w,h=192,96
    vv,uu=np.mgrid[:h,:w]
    u=(uu+.5)/w;v=(vv+.5)/h
    phase=(8*u+.20*np.sin(2*np.pi*v))%1
    border=np.exp(-((np.minimum(phase,1-phase))/.060)**2)
    inlay=np.exp(-((phase-.5)/.095)**2)*(0.45+0.55*(.5+.5*np.cos(6*np.pi*v)))
    base=np.empty((h,w,3),float)
    teal=np.array([.085,.48,.56])
    ivory=np.array([.75,.86,.78])
    gold=np.array([.92,.55,.16])
    base=teal+(ivory-teal)*inlay[...,None]
    base=base+(gold-base)*border[...,None]
    # Independent packed physical rough/metal/AO, same authored UV chart.
    rough=.53-.24*border+.12*inlay
    metallic=.22+.65*border+.10*inlay
    ao=.97-.13*inlay-.05*border
    orm=np.stack([ao,rough,metallic],axis=-1)
    # Smooth engraved tangent-frame relief: explicit outward directions,
    # modest slopes from periodic analytic grooves, not displacement.
    nx=.18*np.sin(2*np.pi*(8*u+2*v))+.045*np.sin(2*np.pi*16*u)
    ny=.13*np.sin(2*np.pi*(4*v-2*u))
    nz=np.sqrt(1-nx*nx-ny*ny)
    normal=.5+.5*np.stack([nx,ny,nz],axis=-1)
    to16=lambda a:np.rint(np.clip(a,0,1)*65535).astype(np.uint16)
    maps=[reviewed_tiff(folder/'artisan-enamel-base.tiff',to16(base),
                        dict(kind='color',gamut_id=0,transfer='srgb')),
          reviewed_tiff(folder/'artisan-packed-orm.tiff',to16(orm),dict(kind='data')),
          reviewed_tiff(folder/'artisan-engraved-normal.tiff',to16(normal),dict(kind='data'))]
    for name,p in [('color',base),('orm',orm),('normal',normal)]:
        Image.fromarray(np.rint(p*255).astype(np.uint8)).save(folder/(name+'-display.png'))
    return maps


def authored_args(source,digest,dest,maps):
    a=scene_args(source,digest,dest)
    hero=a['scene']['materials'][0]
    hero.update(albedo=[.85,.85,.85],metallic=.91,roughness=.8,ao_strength=.67,normal_scale=.72)
    slot=lambda i:dict(image=i,wrap_s='repeat',wrap_t='repeat',linear=True)
    hero.update(base=slot(0),metal_rough=slot(1),occlusion=slot(1),normal=slot(2))
    a['options']['pixel_grid']=2
    a['reviewed_textures']=maps
    a['normal_tangent_contract']='authored_native_uv_tangent_frame'
    return a


def panel(out,plates,scalar,center,textured,report):
    C=Image.new('RGB',(1440,1010),'#10161f')
    d=ImageDraw.Draw(C)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=25,c='#f0f5f8'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):
        C.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
        d.rectangle((x,y,x+w,y+h),outline='#2e4050',width=1)
    t(48,27,'KIMO   /   MATERIAL & SHOT LAB',24,'#68e2cb')
    t(48,67,'Native textured material inside a real shot',43)
    t(48,125,'Reviewed TIFF16 PBR maps • actual geometric shutter/receiver shadows • licensed CC0 video',23,'#a4b5c6')
    d.line((48,170,1392,170),fill='#2e4050',width=2)
    pic(scalar[1],48,190,656,369);pic(textured[1],736,190,656,369)
    t(48,574,'01   Same native geometry, scalar material',23)
    t(736,574,'02   Reviewed material maps on actual geometry',23)
    d.line((48,617,1392,617),fill='#2e4050',width=2)
    # True native center/exposure examples zoomed using the exact same crop.
    crop=(70,43,215,135)
    x0,y0,x1,y1=crop
    pic(center[1][y0:y1,x0:x1],48,637,270,171)
    pic(textured[1][y0:y1,x0:x1],330,637,270,171)
    t(48,819,'Center sample detail',18);t(330,819,'Four-tap actual exposure',18)
    pic(plates[1],612,637,198,112);t(612,759,'Reviewed photograph',18)
    for idx,name in enumerate(['color','orm','normal']):
        map_im=Image.open(out/'reviewed-textures'/f'{name}-display.png').resize((64,32),Image.Resampling.BILINEAR)
        C.paste(map_im,(612+idx*66,789))
    t(612,829,'Actual authored material TIFFs',18)
    d.rounded_rectangle((839,631,1392,856),radius=12,fill='#182835')
    t(864,649,f"{report['timeline']['timeline_exact_bit_words']:,}",41,'#68e2cb')
    t(864,695,'FLOAT32 words matched in native timeline replay',19)
    t(864,736,f"{report['texture_vs_scalar_pixels']:,} pixels changed by reviewed maps",21)
    t(864,773,f"{report['texture_subsamples']:,} actual textured surface samples",20)
    t(864,809,'One prepared mip set for the whole shot',20,'#a4b5c6')
    t(48,881,'Authored tangent chart, finite photo-projection receiver and camera; actual world-space illumination.',21)
    t(48,919,'bellergy / CC0 1.0 • No recovered water depth, photographic lighting inference or post-process motion blur.',19,'#a4b5c6')
    d.line((48,961,1392,961),fill='#2e4050',width=2)
    t(48,974,'sRGB display clamp only; actual scene-linear FLOAT EXRs retain HDR.',18,'#a4b5c6')
    C.save(out/'native-textured-registered-stock-panel.png')


def run(exe,source,out,allow_preliminary=False):
    out.mkdir(parents=True,exist_ok=False)
    maps=studio_maps(out/'reviewed-textures')
    plates=stock_frames(source,W,H)
    folder=out/'reviewed-stock'
    manifest,digest=write_sequence(folder,plates,first=0,rate=(25,1))
    a=authored_args(folder,digest,out/'native-textured',maps)
    scalar=copy.deepcopy(a);scalar.pop('reviewed_textures');scalar.pop('normal_tangent_contract')
    hero=scalar['scene']['materials'][0]
    for slot in ['base','metal_rough','occlusion','normal']:hero[slot]=None
    # Fair scalar lookdev remains the same shape, lights, tracks, shutter.
    hero.update(albedo=[.14,.38,.44],metallic=.46,roughness=.34)
    scalar['output_dir']=str(out/'native-scalar')
    center=copy.deepcopy(a);center['output_dir']=str(out/'native-texture-center')
    center['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call('render_scene3d_registered_composite_sequence',**a)
        textured,timeline=verify_package(k,r,out/'native-textured',plates,manifest,first=0,rate=(25,1),record_start=7)
        rs=k.call('render_scene3d_registered_composite_sequence',**scalar)
        rc=k.call('render_scene3d_registered_composite_sequence',**center)
    scalar_images=[read(out/'native-scalar'/fname(i),i,(25,1)) for i in range(3)]
    center_images=[read(out/'native-texture-center'/fname(i),i,(25,1)) for i in range(3)]
    chart_gate='validated_normal_chart_triangles' in r['frame_stats'][0]['stats']
    if not allow_preliminary:assert chart_gate
    metrics=[]
    for i,(p,s,mid,plate) in enumerate(zip(textured,scalar_images,center_images,plates)):
        st=r['frame_stats'][i]['stats']
        other=rs['frame_stats'][i]['stats']
        # Opaque reviewed textures cannot change geometric receiver shadow
        # visibility or hit coverage (including maps with perturbed normals).
        for key in ['primary_rays','foreground_subsamples','receiver_subsamples','receiver_blocked_rays','receiver_shadowed_subsamples','receiver_holdout_subsamples','outside_receiver_subsamples']:
            assert st[key]==other[key],(key,st[key],other[key])
        same=np.all(p.view('u4')==plate.view('u4'),axis=-1)
        assert st['unchanged_pixels']==int(same.sum())
        assert st['textured_subsamples']>0 and st['receiver_blocked_rays']>0
        assert st['charged_texture_fetches']==st['textured_subsamples']*32
        if chart_gate:assert st['validated_normal_chart_triangles']>0
        diff=np.max(abs(p[...,:3].astype(float)-s[...,:3].astype(float)),axis=-1)
        motion=np.max(abs(p[...,:3].astype(float)-mid[...,:3].astype(float)),axis=-1)
        assert diff.max()>.05 and motion.max()>.05
        metrics.append(dict(frame=i,unchanged_rgba_pixels=int(same.sum()),texture_vs_scalar_pixels=int((diff>1e-5).sum()),
                            textured_exposure_vs_center_pixels=int((motion>1e-5).sum()),texture_max_abs=float(diff.max()),
                            exposure_max_abs=float(motion.max()),native_peak=float(p[...,:3].max()),stats=st))
        display(p).save(out/f'textured-frame-{i}.png')
    report=dict(binary_sha256=sha(exe),stock_sha256=sha(source),source_credit='bellergy / CC0 1.0',
        stock_source='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        source_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        registration_scope='author-defined camera and finite photo-projection receiver, not inferred ocean geometry',
        size=[W,H],rate=dict(num=25,den=1),frame_metrics=metrics,timeline=timeline,
        actual_normal_chart_guard=chart_gate,
        reviewed_map_inputs=maps,texture_stats=r['texture_stats'],
        texture_subsamples=sum(x['stats']['textured_subsamples'] for x in metrics),
        texture_vs_scalar_pixels=sum(x['texture_vs_scalar_pixels'] for x in metrics),
        textured_exposure_vs_center_pixels=sum(x['textured_exposure_vs_center_pixels'] for x in metrics),
        receiver_occlusion_identical_to_scalar=True,
        whole_shot={key:r[key] for key in ['planned_rays','actual_traversal_work','compiled_triangle_samples','samples_per_pixel']})
    assert report['texture_stats']['prepared_once_per_shot']
    assert all(sha(Path(m['source_path']))==m['sha256'] for m in maps)
    panel(out,plates,scalar_images,center_images,textured,report)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True);p.add_argument('--allow-preliminary',action='store_true')
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve(),a.allow_preliminary)

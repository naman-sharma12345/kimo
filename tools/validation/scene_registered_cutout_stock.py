#!/usr/bin/env python3
"""Actual reviewed geometric cutout in three licensed CC0 video frames.
Original ornamental lattice; real primary, foreground and receiver shadow
intersections on authored geometry, not inferred water geometry or a post-mask.
"""
import argparse
import copy
import json
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from scene_registered_texture_reference import reviewed_tiff
from scene_registered_cutout_reference import uv_quad,matrix
from scene_registered_sequence_reference import Kimo,sha,write_sequence,verify_package,read,fname
from scene_registered_sequence_stock import stock_frames,quat_euler
from scene_hdr_studio_study import m,primitive,world,node
from scene_registered_composite_stock import display

W,H=240,135


def artisan_mask(out):
    # Original planar geometric silhouette. Continuous grayscale transition
    # describes a subtexel contour; the renderer thresholds actual UV hits.
    n=256
    yy,xx=np.mgrid[:n,:n]
    x=2*(xx+.5)/n-1;y=2*(yy+.5)/n-1
    r=np.hypot(x,y);theta=np.arctan2(y,x)
    outer=.045-abs(r-.88)
    inner=.04-abs(r-.20)
    rose=.039-abs(r-(.55+.14*np.cos(8*theta+.25)))
    # Alternating bowed ribs relay light through the ornamental openings.
    ribs=np.minimum(np.minimum(r-.20,.88-r),.035-abs(r*np.sin(4*theta+1.4*r)))
    small=.032-abs(r-(.77+.045*np.cos(16*theta)))
    signed=np.maximum.reduce([outer,inner,rose,ribs,small])
    q=np.clip(.5+signed*72,0,1)
    tex=np.repeat(np.rint(q*65535).astype(np.uint16)[...,None],3,axis=-1)
    Image.fromarray(np.rint(q*255).astype(np.uint8)).save(out/'authored-lattice-mask.png')
    return reviewed_tiff(out/'authored-lattice-mask.tiff',tex,dict(kind='data'))


def authored(source,digest,dest,mask):
    card=uv_quad((-1.0,1.0,-1.0,1.0))
    orb=primitive('sphere',radius=.55,longitude_slices=26,latitude_slices=14)
    second=primitive('sphere',radius=.29,longitude_slices=20,latitude_slices=10)
    ring=primitive('torus',major_radius=.93,minor_radius=.027,radial_segments=44,tubular_segments=8)
    gold=m([.68,.36,.095],.65,.37);gold['double_sided']=True
    scene=dict(sources=[card,orb,second,ring],
      materials=[gold,m([.66,.81,.9],.11,.46),m([.035,.34,.39],.63,.28),m([.53,.23,.055],.75,.29)],
      nodes=[node(0,0,world(.2,.33,4.05,0.,9.,-12.,[1.,1.,1.])),
             node(1,1,world(.76,.59,4.77,0.,0.,0.,[1.,1.,1.])),
             node(2,2,world(1.82,.83,4.4,0.,0.,0.,[1.,1.,1.])),
             # Native torus lies XZ; rotate 90 degrees about X to form
             # a physical border in the same plane as the authored cutout.
             node(3,3,world(.2,.33,4.05,90.,9.,-12.,[1.,1.,1.]))],
      lights=[dict(kind='directional',travel_direction=[.58,.41,1.],radiance=[2.2,1.8,1.4]),
              dict(kind='point',position=[2.4,-.8,2.4],intensity=[14.,22.,31.],min_distance=.1)],
      camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=.70,focal_length=1.,near=.1))
    opts=dict(receiver=dict(center=[0.,1.07,7.],normal=[0.,0.,-1.],u_axis=[1.,0.,0.],half_size=[4.5,1.8]),
              pixel_grid=2,ambient_irradiance=[.18,.23,.29])
    # The 240x135 x 3 x 16-sample stock fixture retains actual camera
    # quality and two direct lights. An initial six-beam version hit the
    # preexisting 200M native traversal cap; the independent SDK fixture
    # still validates actual finite-area lights separately.
    times=[-.04,.12]
    motion=[[.0,.31,4.05],[.65,.38,4.05]]
    anim=dict(nodes=[dict(node=0,translation=dict(times=times,values=motion),
                          rotation=dict(times=times,values=[quat_euler(0,14,-13),quat_euler(0,-18,13)])),
                      dict(node=3,translation=dict(times=times,values=motion),
                          rotation=dict(times=times,values=[quat_euler(90,14,-13),quat_euler(90,-18,13)]))])
    return dict(scene=scene,animation=anim,options=opts,registration='per_frame_frozen_pinhole',
         plate_directory=str(source),manifest_sha256=digest,
         shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=4),
         reviewed_textures=[mask],cutout_materials=[dict(material=0,slot=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=True),cutoff=.5)],
         output_dir=str(dest))


def panel(out,plates,solid,mid,cut,report):
    C=Image.new('RGB',(1440,1020),'#10161f');d=ImageDraw.Draw(C)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=25,c='#f0f5f8'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):
        C.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
        d.rectangle((x,y,x+w,y+h),outline='#2e4050',width=1)
    t(48,27,'KIMO   /   GEOMETRIC VISIBILITY LAB',24,'#68e2cb')
    t(48,67,'Cutout geometry that actually casts patterned shadows',37)
    t(48,127,'Reviewed TIFF16 contour • true camera and light intersections • real licensed CC0 plate',22,'#a4b5c6')
    d.line((48,171,1392,171),fill='#2e4050',width=2)
    pic(solid[1],48,192,656,369);pic(cut[1],736,192,656,369)
    t(48,577,'01   Same opaque card and native objects',22)
    t(736,577,'02   True holes reveal plate and deeper CGI',22)
    d.line((48,618,1392,618),fill='#2e4050',width=2)
    crop=(77,40,216,135);x0,y0,x1,y1=crop
    pic(mid[1][y0:y1,x0:x1],48,638,270,185)
    pic(cut[1][y0:y1,x0:x1],330,638,270,185)
    t(48,834,'Native center exposure',18);t(330,834,'Four actual shutter taps',18)
    pic(plates[1],612,638,198,112)
    mask=Image.open(out/'authored-lattice-mask.png').resize((72,72),Image.Resampling.LANCZOS).convert('RGB')
    C.paste(mask,(612,758));t(692,778,'Authored',17);t(692,803,'UV contour',17)
    d.rounded_rectangle((839,635,1392,864),radius=12,fill='#182835')
    t(864,651,f"{report['timeline']['timeline_exact_bit_words']:,}",41,'#68e2cb')
    t(864,700,'FLOAT32 words matched native timeline replay',19)
    t(864,740,f"{report['mask_holes']['primary']:,} rejected camera-mask intersections",19)
    t(864,774,f"{report['mask_holes']['receiver_shadow']:,} light intersections through holes",19)
    t(864,809,'No post alpha, no averaged-mask threshold',19,'#a4b5c6')
    t(48,894,'Original ornamental planar cutout and authored native border/objects; actual world-space shadow segments.',20)
    t(48,930,'bellergy / CC0 1.0 • Author-defined photo-projection receiver, not recovered sea geometry.',20,'#a4b5c6')
    d.line((48,972,1392,972),fill='#2e4050',width=2)
    t(48,986,'Display sRGB clamp only; native FLOAT32 EXRs retain scene-linear HDR.',18,'#a4b5c6')
    C.save(out/'native-geometric-cutout-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    mask=artisan_mask(out)
    plates=stock_frames(stock,W,H);source=out/'reviewed-stock'
    manifest,digest=write_sequence(source,plates,first=0,rate=(25,1))
    a=authored(source,digest,out/'native-cutout',mask)
    solid=copy.deepcopy(a);solid.pop('reviewed_textures');solid.pop('cutout_materials');solid['output_dir']=str(out/'native-opaque')
    center=copy.deepcopy(a);center['output_dir']=str(out/'native-center');center['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call('render_scene3d_registered_composite_sequence',**a)
        cut,timeline=verify_package(k,r,out/'native-cutout',plates,manifest,first=0,rate=(25,1),record_start=7)
        rs=k.call('render_scene3d_registered_composite_sequence',**solid)
        rm=k.call('render_scene3d_registered_composite_sequence',**center)
    opaque=[read(out/'native-opaque'/fname(i),i,(25,1)) for i in range(3)]
    mid=[read(out/'native-center'/fname(i),i,(25,1)) for i in range(3)]
    metrics=[]
    paths=['primary','foreground_shadow','receiver_shadow']
    holes={q:0 for q in paths};candidates={q:0 for q in paths}
    for i,(p,o,m,plate) in enumerate(zip(cut,opaque,mid,plates)):
        st=r['frame_stats'][i]['stats'];other=rs['frame_stats'][i]['stats'];c=st['cutout']
        assert c['validated_chart_triangles']==8 and st['primary_rays']==other['primary_rays']
        assert st['foreground_subsamples']<other['foreground_subsamples']
        assert st['receiver_blocked_rays']<other['receiver_blocked_rays']
        assert c['charged_mask_texel_fetches']==4*sum(c[q]['intersections'] for q in paths)
        for q in paths:
            candidates[q]+=c[q]['intersections'];holes[q]+=c[q]['holes']
            assert c[q]['holes']>0
        delta=np.max(abs(p[...,:3].astype(float)-o[...,:3].astype(float)),axis=-1)
        motion=np.max(abs(p[...,:3].astype(float)-m[...,:3].astype(float)),axis=-1)
        same=np.all(p.view('u4')==plate.view('u4'),axis=-1)
        assert delta.max()>.05 and motion.max()>.05 and st['unchanged_pixels']==int(same.sum())
        metrics.append(dict(frame=i,opaque_to_cutout_pixels=int((delta>1e-5).sum()),
            actual_exposure_vs_center_pixels=int((motion>1e-5).sum()),unchanged_rgba_pixels=int(same.sum()),
            opaque_to_cutout_max=float(delta.max()),shutter_to_center_max=float(motion.max()),
            native_peak=float(p[...,:3].max()),native_stats=st,opaque_stats=other))
        display(p).save(out/f'cutout-frame-{i}.png')
    assert timeline['timeline_exact_bit_words']==W*H*4*3
    assert 'cutout_stats' not in rs and 'texture_stats' not in rs
    assert sum(x['native_stats']['cutout']['charged_mask_texel_fetches'] for x in metrics)==r['cutout_stats']['charged_mask_texel_fetches']
    assert r['cutout_stats']['charged_mask_texel_fetches']<=r['cutout_stats']['planned_mask_texel_fetches']
    assert sha(Path(mask['source_path']))==mask['sha256']
    report=dict(binary_sha256=sha(exe),stock_sha256=sha(stock),source_credit='bellergy / CC0 1.0',
        stock_source='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        source_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        registration_scope='author-defined photo-projection receiver and camera, no inferred water depth',
        size=[W,H],rate=dict(num=25,den=1),mask=mask,mask_holes=holes,mask_candidates=candidates,
        timeline=timeline,frame_metrics=metrics,cutout_stats=r['cutout_stats'],
        whole_shot={k:r[k] for k in ['planned_rays','actual_traversal_work','compiled_triangle_samples','samples_per_pixel']})
    panel(out,plates,opaque,mid,cut,report)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""A moving stained optical gel over actual CC0 aerial footage. Native camera
and direct-light segments see the same authored optical depths at each tap.
Not refractive glass; the receiver is a deliberately authored photo projection.
"""
import argparse,copy,json
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from scene_registered_absorber_reference import C,sentinel
from scene_registered_texture_reference import reviewed_tiff
from scene_registered_cutout_reference import uv_quad
from scene_registered_sequence_reference import Kimo,sha,write_sequence,verify_package,read,fname
from scene_registered_sequence_stock import stock_frames,quat_euler
from scene_hdr_studio_study import m,primitive,world,node
from scene_registered_composite_stock import display

W,H=240,135

def authored_gel(out):
    n=256;y,x=np.mgrid[:n,:n];x=(x+.5)*2/n-1;y=(y+.5)*2/n-1;r=np.hypot(x,y);angle=np.arctan2(y,x)
    # Original medallion: 12 iris petals plus rings and warm brass mullions.
    theta=angle+.32*np.sin(4*r);s=np.cos(6*theta)
    petal=r-(.46+.19*np.cos(6*theta));outer=r-(.73+.052*np.cos(12*theta))
    sector=np.floor((theta+np.pi)*6/np.pi).astype(int)
    palette=np.array([[.19,.93,.78],[.80,.25,.55],[.96,.66,.20],[.35,.22,1.],[.55,.91,.15],[.18,.65,.99]])
    band=np.where(r<.17,4,np.where(petal<0,0,np.where(outer<0,2,3)))
    rgb=palette[(sector//2+band)%len(palette)]
    # Author independent natural-log depths; zeros outside perimeter are
    # completely clear, not a separately postprocessed alpha silhouette.
    density=-np.log(np.maximum(.055,rgb**2.8))
    leading=np.minimum.reduce([abs(r-.16),abs(r-.855),abs(petal),abs(outer),abs(np.sin(6*theta))*np.maximum(r,.01)])
    blend=np.clip((.018-leading)/.011,0,1)[...,None]
    density=density*(1-blend)+np.array([1.0,1.7,3.0])*blend
    density*=np.clip((.87-r)/.012,0,1)[...,None]
    q=np.rint(np.clip(density/3.2,0,1)*65535.).astype(np.uint16)
    display(np.exp(-3.2*q.astype(float)/65535.)).save(out/'gel-normal-transmittance.png')
    return reviewed_tiff(out/'medallion-rgb-depth.tif',q,dict(kind='data'))

def authored(source,digest,dest,tex):
    ball=primitive('sphere',radius=.57,longitude_slices=22,latitude_slices=12)
    ring=primitive('torus',major_radius=.883,minor_radius=.026,radial_segments=40,tubular_segments=8)
    little=primitive('sphere',radius=.28,longitude_slices=18,latitude_slices=10)
    scene=dict(sources=[uv_quad((-1,1,-1,1)),ball,ring,little],
        materials=[sentinel(),m([.82,.87,.9],.13,.42),m([.75,.37,.085],.71,.29),m([.88,.78,.61],.27,.37)],
        nodes=[node(0,0,world(.31,.31,4.1,0.,3.,0.,[1,1,1])),
               node(1,1,world(.78,.55,4.96,0,0,0,[1,1,1])),
               node(2,2,world(.31,.31,4.1,90.,3.,0.,[1,1,1])),
               node(3,3,world(1.63,.97,4.7,0,0,0,[1,1,1]))],
        lights=[dict(kind='directional',travel_direction=[.52,.32,1.],radiance=[2.2,2.,1.8]),
                dict(kind='point',position=[-.7,-.68,1.4],intensity=[18.,17.,20.],min_distance=.1)],
        camera=dict(eye=[0,0,0],pan=0.,tilt=0.,roll=0.,sensor_height=.70,focal_length=1.,near=.1))
    times=[-.04,.12];translations=[[-.03,.18,4.1],[.66,.52,4.1]]
    animation=dict(nodes=[dict(node=i,translation=dict(times=times,values=translations),
                rotation=dict(times=times,values=[quat_euler(x,16,-14),quat_euler(x,-21,16)])) for i,x in [(0,0.),(2,90.)]])
    return dict(scene=scene,animation=animation,options=dict(receiver=dict(center=[0.,.85,7.],normal=[0,0,-1],u_axis=[1,0,0],half_size=[4.6,2.]),
                 ambient_irradiance=[.24,.27,.32],pixel_grid=2),registration='per_frame_frozen_pinhole',
                 shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=4),
                 plate_directory=str(source),manifest_sha256=digest,reviewed_textures=[tex],
                 thin_absorbers=[dict(material=0,normal_optical_depth=[3.2]*3,slot=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=True))],output_dir=str(dest))

def panel(out,clear,img,plates,replay,counters):
    C=Image.new('RGB',(1440,996),'#10161f');d=ImageDraw.Draw(C)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=22,c='#f0f5f8'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    def pic(v,x,y,w,h):C.paste(display(v).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    t(48,28,'KIMO    /    OPTICAL SHEET STUDY',23,'#76d9d5')
    t(48,72,'The moving medallion',42)
    t(48,134,'A patterned optical gel filters both the camera view and the light falling on the scene.',22,'#b5c4d2')
    d.line((48,175,1392,175),fill='#304454')
    pic(clear[1],48,194,656,369);pic(img[1],736,194,656,369)
    t(48,579,'01    Zero optical depth',22);t(736,579,'02    Scene-linear RGB absorption',22)
    d.line((48,622,1392,622),fill='#304454')
    for k,x in enumerate([48,382,716]):
        pic(img[k][39:125,77:198],x,644,308,219);t(x,873,f'Exposed source frame 0{k+1}',19,'#b5c4d2')
    sw=Image.open(out/'gel-normal-transmittance.png').resize((117,117),Image.Resampling.LANCZOS);C.paste(sw,(1065,647))
    t(1195,675,'Authored RGB',18);t(1195,701,'optical filter',18)
    t(1065,793,f"{replay['timeline_exact_bit_words']:,} exact",28,'#76d9d5');t(1065,837,'FLOAT32 words on replay',18)
    d.line((48,918,1392,918),fill='#304454')
    t(48,935,'bellergy / CC0 aerial plate; artist-placed CGI and receiver. Display is sRGB-clamped, source masters are scene-linear.',18,'#a5b7c8')
    C.save(out/'native-optical-sheet-stock-panel.png')

def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);tex=authored_gel(out);plates=stock_frames(stock,W,H)
    source=out/'reviewed-stock';m,h=write_sequence(source,plates,first=0,rate=(25,1))
    a=authored(source,h,out/'native-gel',tex);z=copy.deepcopy(a);z['thin_absorbers'][0]['normal_optical_depth']=[0]*3;z['output_dir']=str(out/'clear')
    center=copy.deepcopy(a);center['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1);center['output_dir']=str(out/'center')
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);img,replay=verify_package(k,r,out/'native-gel',plates,m,first=0,rate=(25,1))
        k.call(C,**z);k.call(C,**center)
    clear=[read(out/'clear'/fname(i),i,(25,1)) for i in range(3)]
    mid=[read(out/'center'/fname(i),i,(25,1)) for i in range(3)]
    counters={q:sum(x['stats']['thin_absorbers'][q] for x in r['frame_stats']) for q in ['primary_crossings','receiver_shadow_crossings','foreground_shadow_crossings']}
    assert min(counters.values())>0 and replay['timeline_exact_bit_words']==3*4*W*H
    frames=[]
    for i,p in enumerate(img):
        dif=np.abs(p[...,:3].astype(float)-clear[i][...,:3]);shut=np.max(abs(p.astype(float)-mid[i]),-1)
        # Nonuniform RGB ratios distinguish physical coloration from a neutral ND filter.
        valid=np.min(clear[i][...,:3],-1)>.01
        ratio=np.divide(p[...,:3],clear[i][...,:3],where=valid[...,None],out=np.ones_like(p[...,:3]))
        chroma=valid & (np.ptp(ratio,axis=-1)>.15)
        assert chroma.sum()>300 and (shut>.005).sum()>100
        frames.append(dict(frame=i,finite_chromatic_difference_pixels=int(chroma.sum()),changed_vs_clear=int((dif.max(-1)>1e-5).sum()),
                  changed_vs_center=int((shut>1e-5).sum()),peak_native=float(p[...,:3].max()),native_stats=r['frame_stats'][i]['stats']))
        display(p).save(out/f'medallion-{i}.png')
    report=dict(binary_sha256=sha(exe),source='bellergy / CC0 1.0',source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        source_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        stock_derivative_sha256=sha(stock),source_registration='artist-defined, not inferred sea geometry',authored_role='pure absorption; no Fresnel, refraction or scattering',
        reviewed_texture=tex,registered_size=[W,H],direct_paths=counters,admission=r['thin_absorber_stats'],timeline=replay,frames=frames)
    panel(out,clear,img,plates,replay,counters);(out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

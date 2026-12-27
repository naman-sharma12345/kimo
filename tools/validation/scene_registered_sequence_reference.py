#!/usr/bin/env python3
"""Actual native registered animated shot, independent exact rational camera
and geometry/shadow oracle, official OpenEXR SDK and native timeline replay.
"""
import argparse
import copy
import hashlib
import json
import math
import os
from pathlib import Path
import sys
import numpy as np
import OpenEXR as exr

ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo,KimoError
from scene_registered_composite_reference import quad, CHROMA

N,D=24000,1001
FIRST=101


def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def wordsha(p):return hashlib.sha256(np.ascontiguousarray(p,dtype='<f4').tobytes()).hexdigest()
def fname(frame):return f'frame_{frame:08}.exr'


def write_sequence(directory,plates,first=FIRST,rate=(N,D),gamut=0):
    directory.mkdir(parents=True,exist_ok=False)
    h,w=plates[0].shape[:2]
    rows=[]
    for i,p in enumerate(plates):
        frame=first+i;path=directory/fname(frame)
        assert p.shape==(h,w,4) and p.dtype==np.float32
        hdr=dict(compression=exr.ZIP_COMPRESSION,chromaticities=CHROMA,whiteLuminance=100.,
                 kimoAlphaMode='straight',colorInteropID='lin_rec709_scene',kimoPlateFrame=frame,
                 kimoPlateRateNum=rate[0],kimoPlateRateDen=rate[1])
        exr.File(hdr,{c:np.ascontiguousarray(p[...,j]) for j,c in enumerate('RGBA')}).write(str(path))
        rows.append(dict(frame=frame,file=path.name,bytes=path.stat().st_size,sha256=sha(path)))
    m=dict(schema='kimo.verified-exr-sequence.1',width=w,height=h,first_frame=first,
           rate=dict(num=rate[0],den=rate[1]),transfer='scene_linear',gamut=gamut,
           reference_white_nits=100.,alpha='straight',storage='float32',frames=rows)
    path=directory/'manifest.json';path.write_text(json.dumps(m,indent=2)+'\n')
    return m,sha(path)


def read(path,frame=None,rate=(N,D)):
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();h=f.header()
        assert set(c)==set('RGBA') and all(v.pixels.dtype==np.float32 for v in c.values())
        assert h['whiteLuminance']==100. and h['pixelAspectRatio']==1.
        np.testing.assert_allclose(h['chromaticities'],CHROMA,rtol=0.,atol=1e-6)
        if frame is not None:
            assert h['kimoAlphaMode']=='straight'
            assert (h['kimoPlateFrame'],h['kimoPlateRateNum'],h['kimoPlateRateDen'])==(frame,*rate)
        p=np.stack([c[n].pixels.copy() for n in 'RGBA'],axis=-1)
    assert np.isfinite(p).all()
    return p


def mat():
    return dict(albedo=[.5,.5,.5],metallic=0.,roughness=.5,base=None,metal_rough=None,
                occlusion=None,normal=None,ao_strength=1.,normal_scale=1.,double_sided=False)


def plate_pixels(frame,w=16,h=16):
    y,x=np.mgrid[:h,:w]
    p=np.stack([2.+(frame-101)*.25+x*.125,-.5-y*.125,.5+x*.25,np.ones_like(x)],axis=-1).astype(np.float32)
    if h>2:p[2,0,2]=-0.
    return p


def request(source,digest,out):
    # Independent known geometric fixture; 16x16 legal native project canvas.
    geo=quad((-1.125,.125,-.75,.75))
    # previous static proof quad helper produces exactly this source shape.
    scene=dict(sources=[geo],nodes=[dict(source=0,material=0,world=[[1,0,0,0],[0,1,0,0],[0,0,1,2],[0,0,0,1]])],
               materials=[mat()],
               lights=[dict(kind='directional',travel_direction=[.35,0,1],radiance=[2,4,1])],
               camera=dict(eye=[0,0,0],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    times=[100*D/N,104*D/N]
    anim=dict(nodes=[dict(node=0,translation=dict(times=times,values=[[-.2,0,2],[.6,0,2]]))],
              camera=dict(eye=dict(times=times,values=[[-.177,0,0],[.313,0,0]])),
              lights=[dict(light=0,radiance=dict(times=times,values=[[2,4,1],[6,1,3]]))])
    opts=dict(receiver=dict(center=[0,0,4],normal=[0,0,-1],u_axis=[1,0,0],half_size=[3,3]),
              ambient_irradiance=[1,2,.5],pixel_grid=2)
    return dict(scene=scene,animation=anim,options=opts,plate_directory=str(source),
                manifest_sha256=digest,registration='per_frame_frozen_pinhole',
                shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=4),output_dir=str(out))


def frame_oracle(frame,p,frozen=True):
    h,w=p.shape[:2];out=np.empty_like(p);hits=blocked=0
    l=np.array([-.35,0.,-1.]);l/=np.linalg.norm(l);nl=-l[2]
    amb=np.array([1.,2.,.5])
    offs=[-.375,-.125,.125,.375]
    for y in range(h):
        for x in range(w):
            sum_rgb=np.zeros(3);unchanged=True
            for off in offs:
                f=(frame+off-100)/4
                cx=-.177+.49*((frame if frozen else frame+off)-100)/4
                tx=-.2+.8*f
                radiance=np.array([2+4*f,4-3*f,1+2*f])
                inside=lambda xx,yy:-1.125+tx<=xx<=.125+tx and abs(yy)<=.75
                for vs in range(2):
                    for us in range(2):
                        dx=(x+(us+.5)/2-w/2)/h;dy=(y+(vs+.5)/2-h/2)/h
                        if inside(cx+2*dx,2*dy):
                            hits+=1;unchanged=False
                            view=np.array([-dx,-dy,-1.]);view/=np.linalg.norm(view)
                            half=l+view;half/=np.linalg.norm(half)
                            nv=-view[2];nh=-half[2];vh=np.dot(view,half);a2=.5**4
                            df=.04+.96*(1-vh)**5
                            dist=a2/(math.pi*(1+nh*nh*(a2-1))**2)
                            vis=.5/(nl*math.sqrt(nv*nv*(1-a2)+a2)+nv*math.sqrt(nl*nl*(1-a2)+a2))
                            brdf=.5*(1-df)/math.pi+df*dist*vis
                            sum_rgb+=amb*.5/math.pi+radiance*nl*brdf
                        elif inside(cx+4*dx-.7,4*dy):
                            blocked+=1;unchanged=False
                            sum_rgb+=p[y,x,:3].astype(float)*amb/(amb+radiance*nl)
                        else:
                            sum_rgb+=p[y,x,:3]
            out[y,x,:3]=p[y,x,:3] if unchanged else sum_rgb/16.
            out[y,x,3]=1.
    return out,hits,blocked


def verify_package(k,result,dest,source_plates,manifest,first=FIRST,rate=(N,D),record_start=7):
    package=result['package']
    assert sha(dest/'manifest.json')==package['manifest_sha256']
    assert sha(dest/'provenance.json')==package['provenance_sha256']
    m=json.loads((dest/'manifest.json').read_text())
    assert m['frames']==[{key:row[key] for key in ['frame','file','bytes','sha256']} for row in package['frames']]
    assert m['rate']=={'num':rate[0],'den':rate[1]} and m['first_frame']==first
    assert m['schema']=='kimo.verified-exr-sequence.1' and m['alpha']=='straight'
    rgb=[]
    for i,row in enumerate(m['frames']):
        frame=first+i;path=dest/row['file'];p=read(path,frame,rate)
        assert sha(path)==row['sha256'] and path.stat().st_size==row['bytes']
        assert wordsha(p)==package['frames'][i]['straight_rgba_f32le_sha256']
        assert np.all(p[...,3]==1.)
        rgb.append(p)
    w,h=m['width'],m['height']
    k.call('new_project',width=w,height=h,fps=rate[0]/rate[1],render_quality='current')
    k.call('set_color_pipeline',settings=dict(enabled=True,working_gamut=0,input_gamut=0,input_transfer=1))
    track=k.call('add_track')['track_id']
    ingest=k.call('ingest_verified_exr_sequence',directory=str(dest),manifest_sha256=package['manifest_sha256'],
                  track_id=track,record_start_frame=record_start)
    for i,row in enumerate(ingest['frames']):
        assert row['source_frame']==first+i and row['record_frame']==record_start+i
        assert row['decoded_straight_rgba_f32le_sha256']==wordsha(rgb[i])
    replay=dest.parent/(dest.name+'-timeline-replay')
    k.call('export_scene_linear_exr_sequence',dest_dir=str(replay),start_frame=record_start,frame_count=len(rgb),alpha_mode='associated')
    replay_frames=[]
    for i,p in enumerate(rgb):
        a=read(replay/fname(record_start+i));assert np.array_equal(a,p)
        replay_frames.append(int((a.view('u4')==p.view('u4')).sum()))
    return rgb,dict(ingest_record_frames=[r['record_frame'] for r in ingest['frames']],timeline_exact_numeric_words=sum(p.size for p in rgb),
                    timeline_exact_bit_words=sum(replay_frames),timeline_max_abs=0.,manifest_sha256=package['manifest_sha256'])


def run(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    plates=[plate_pixels(f) for f in range(FIRST,FIRST+3)]
    source=out/'reviewed-source'
    m,digest=write_sequence(source,plates)
    dest=out/'finished-shot'
    a=request(source,digest,dest)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,input_manifest_sha256=digest)
    with Kimo(exe=str(exe),timeout=300.) as k:
        result=k.call('render_scene3d_registered_composite_sequence',**a)
        rgb,ingest=verify_package(k,result,dest,plates,m)
        report['timeline']=ingest
        metrics=[]
        for i,p in enumerate(rgb):
            frame=FIRST+i;want,hits,blocks=frame_oracle(frame,plates[i])
            wrong,wrong_hits,wrong_blocks=frame_oracle(frame,plates[i],frozen=False)
            np.testing.assert_allclose(p,want,rtol=0.,atol=3e-7)
            st=result['frame_stats'][i]['stats']
            assert hits==st['foreground_subsamples'] and blocks==st['receiver_blocked_rays']
            fp=result['frame_plan'][i]
            assert fp['center_seconds']==frame*D/N
            assert fp['tap_times_seconds']==[(frame*8+j)*D/(8*N) for j in [-3,-1,1,3]]
            unchanged=np.all(want.view('u4')==plates[i].view('u4'),axis=-1)
            assert np.array_equal(p[unchanged].view('u4'),plates[i][unchanged].view('u4'))
            metrics.append(dict(source_frame=frame,independent_max_abs=float(abs(want.astype(float)-p.astype(float)).max()),
                exact_words=int((want.view('u4')==p.view('u4')).sum()),total_words=p.size,
                actual_foreground=hits,actual_visible_receiver_blocks=blocks,wrong_camera_foreground=wrong_hits,
                wrong_camera_receiver_blocks=wrong_blocks,wrong_camera_max_abs=float(abs(wrong.astype(float)-p.astype(float)).max()),
                untouched_plate_words=int(unchanged.sum()*4)))
        assert any(x['wrong_camera_foreground']!=x['actual_foreground'] for x in metrics)
        report['independent_frames']=metrics
        report['plan']=result['frame_plan']
        report['whole_shot']={key:result[key] for key in ['planned_rays','actual_traversal_work','compiled_triangle_samples','samples_per_pixel']}
        # Two actual shutter taps: foreground emits via explicit diffuse
        # ambient at z2, then is physically held out by the nearer plane.
        src=out/'rounding-source';_,dg=write_sequence(src,[np.ones((1,1,4),np.float32)])
        rounddest=out/'rounding-output';b=request(src,dg,rounddest)
        b['scene']['sources']=[quad((-1.,1.,-1.,1.))]
        b['scene']['lights']=[]
        cg=1.+1.25*float(np.finfo(np.float32).eps)
        b['options']['ambient_irradiance']=[cg*2*math.pi]*3
        b['options']['pixel_grid']=1
        ts=[(101*4-1)*D/(4*N),(101*4+1)*D/(4*N)]
        b['animation']=dict(nodes=[dict(node=0,translation=dict(times=ts,values=[[0,0,2],[0,0,6]]))])
        b['shutter']['samples']=2
        rr=k.call('render_scene3d_registered_composite_sequence',**b)
        v=read(rounddest/fname(101),101)
        assert int(v[0,0,0].view('u4'))==0x3f800001
        wrong=np.float32((float(np.float32(cg))+1)/2)
        assert int(wrong.view('u4'))==0x3f800000
        assert rr['frame_stats'][0]['stats']['receiver_holdout_subsamples']==1
        report['rounding']={'native_float_word':hex(int(v[0,0,0].view('u4'))),'wrong_double_round':hex(int(wrong.view('u4'))),'actual_holdout_subsamples':1}

        # Actual same-stat 3rd source replacement after earlier frames could
        # have rendered. Private atomic stage must never appear as final.
        original=source/fname(103);raw=original.read_bytes();st=original.stat()
        altered=bytearray(raw);altered[-1]^=1;original.write_bytes(altered)
        os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        refused={}
        def fail(name,req,needle=None):
            target=out/f'refused-{name}';b=dict(req,output_dir=str(target))
            try:k.call('render_scene3d_registered_composite_sequence',**b)
            except KimoError as e:
                assert not target.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                if needle:assert needle in str(e),str(e)
                refused[name]=str(e)
            else:raise AssertionError(name+' unexpectedly accepted')
        fail('same-stat-final-frame',a,'SHA256')
        assert original.read_bytes()==altered
        original.write_bytes(raw)
        fail('unregistered',dict(a,registration='invented-moving-camera'))
        fail('wrong-manifest',dict(a,manifest_sha256='0'*64))
        fail('invalid-shutter',dict(a,shutter=dict(a['shutter'],samples=1)))
        fail('unsupported-lens',dict(a,options=dict(a['options'],lens={})))
        assert [sha(source/row['file']) for row in m['frames']]==[row['sha256'] for row in m['frames']]
        try:k.call('render_scene3d_registered_composite_sequence',**a)
        except KimoError as e: assert 'already exists' in str(e)
        else:raise AssertionError('no clobber')
        assert sha(dest/'manifest.json')==result['package']['manifest_sha256']
        report['refused']=refused
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

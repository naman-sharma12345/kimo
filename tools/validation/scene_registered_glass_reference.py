#!/usr/bin/env python3
"""Independent axis-aligned convex box ray transport and actual calibrated
photographic screen projection. Expected values use analytic box slabs,
Snell/Fresnel/Beer, independent numerical lens inversion, explicit original
bilinear sampling and exact dome cells; no native intersections or shader."""
import argparse
import copy
import json
import math
from pathlib import Path
import numpy as np
import OpenEXR as exr

from scene_registered_lens_reference import calibration, forward, inverse
from scene_registered_probe_reference import probe_file
from scene_registered_sequence_reference import (
    Kimo,KimoError,FIRST,N,D,mat,write_sequence,read,fname,sha,verify_package,
)
from scene_registered_cutout_reference import matrix

C='render_scene3d_registered_glass_sequence'
SIZE=np.array([1.75,1.25,1.0])
BOX=np.array([.125,-.0625,3.])
HALF=np.array([2.9,1.78])
ZSCREEN=6.
ANGLES=[4.,-2.,2.5]
TIMES=[100*D/N,104*D/N]


def camera_matrix(angles):
    a,b,c=np.deg2rad(angles)
    pan=np.array([[np.cos(a),0,np.sin(a)],[0,1,0],[-np.sin(a),0,np.cos(a)]])
    tilt=np.array([[1,0,0],[0,np.cos(b),-np.sin(b)],[0,np.sin(b),np.cos(b)]])
    roll=np.array([[np.cos(c),-np.sin(c),0],[np.sin(c),np.cos(c),0],[0,0,1]])
    return pan@tilt@roll


def dome_values():
    y,x=np.mgrid[:4,:8]
    return np.stack([.18+.31*x,.13+.23*y,.2+.14*((3*x+5*y)%9)],-1).astype('f4')


def plate_values(frame,w,h):
    y,x=np.mgrid[:h,:w]
    q=np.stack([.22+x*.041+(y%3)*.087,.17+y*.062+(x%4)*.053,
        .31+((x*7+y*3+frame)%11)*.12,np.ones_like(x)],-1).astype('f4')
    q[h//2,w//2,:3]=[16.5,7.7,2.3]
    q[0,0,:3]=[-0.,np.finfo('f4').tiny,50.]
    return q


def authored(src,digest,dest,w,h,probe,grid=2,samples=4,rate=(N,D),neutral=False):
    lens=calibration(w,h,neutral=False)
    times=[100*rate[1]/rate[0],104*rate[1]/rate[0]]
    scene=dict(sources=[dict(kind='primitive',primitive=dict(kind='cube',size=SIZE.tolist(),subdivisions=1))],
        nodes=[dict(source=0,material=0,world=matrix(*BOX))],
        materials=[dict(mat(),albedo=[0.]*3,double_sided=False)],lights=[],
        camera=dict(eye=[0.,0.,0.],pan=ANGLES[0],tilt=ANGLES[1],roll=ANGLES[2],
            sensor_height=1.,focal_length=1.,near=.1))
    anim=dict(camera=dict(eye=dict(times=times,values=[[-.125,0,0],[.125,0,0]])),
        nodes=[dict(node=0,translation=dict(times=times,values=[(BOX+[-.125,0,0]).tolist(),(BOX+[.125,0,0]).tolist()]))])
    shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=samples) if samples>1 else dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    opts=dict(photo_plane=dict(center=[0,0,ZSCREEN],normal=[0,0,-1],u_axis=[1,0,0],half_size=HALF.tolist()),pixel_grid=grid,
        projection_contract='visible_static_diffuse_camera_projection',outside_screen='reviewed_environment' if probe else 'explicit_black')
    glass=dict(ior=1. if neutral else 1.5,absorption_per_scene_unit=[0.,0.,0.] if neutral else [.35,.58,.81],max_segments=64,max_absolute_error=1e-6)
    r=dict(scene=scene,animation=anim,options=opts,glass=glass,registration='per_frame_frozen_brown_conrady',calibrated_lens=lens,
        shutter=shutter,plate_directory=str(src),manifest_sha256=digest,output_dir=str(dest))
    if probe:r['reviewed_environment']=probe
    return r


def local_rays(a):
    l=a['calibrated_lens'];g=a['options']['pixel_grid'];h,w=l['height'],l['width']
    y,x,sy,sx=np.indices((h,w,g,g))
    pix=np.stack([x+(sx+.5)/g,y+(sy+.5)/g],-1)
    ideal=inverse(l,pix);xy=(ideal-[l['cx_px'],l['cy_px']])/l['focal_px']
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1),pix


def unit(v):return v/np.linalg.norm(v)


def primary_box(o,d,lo,hi):
    # Independent slab intersection, not native triangle/BVH intersection.
    near=-math.inf;far=math.inf;axis=-1
    for i in range(3):
        if d[i]==0.:
            if o[i]<lo[i] or o[i]>hi[i]:return None
            continue
        l=(lo[i]-o[i])/d[i];r=(hi[i]-o[i])/d[i]
        if l>r:l,r=r,l
        if l>near:near=l;axis=i
        far=min(far,r)
    if near>far or near<.1 or axis<0:return None
    p=o+d*near;n=np.zeros(3);n[axis]=-math.copysign(1.,d[axis])
    return p,n


def interior_box(p,d,lo,hi):
    # Exact next face along each coordinate axis. Exclude the starting
    # face; all actual transport positions remain within the convex box.
    ts=[(hi[i]-p[i])/d[i] if d[i]>0 else (lo[i]-p[i])/d[i] if d[i]<0 else math.inf for i in range(3)]
    ts=[max(0.,t) if t>-1e-11 else t for t in ts]
    i=int(np.argmin(ts));t=ts[i]
    assert math.isfinite(t) and t>1e-12,(p,d,lo,hi,ts)
    q=p+d*t;q[i]=hi[i] if d[i]>0 else lo[i]
    n=np.zeros(3);n[i]=-math.copysign(1.,d[i])
    return q,n,t


def split(i,n,n1,n2):
    c=-float(i@n);assert c>0.
    c=min(c,1.);eta=n1/n2
    ir=unit(i+2*c*n)
    if n1==n2:return 0.,ir,i
    sint2=eta*eta*(1-c*c)
    if sint2>=1.:return 1.,ir,None
    ct=math.sqrt(1-sint2)
    # Independent s/p amplitudes and squared unpolarized power.
    rs=(n1*c-n2*ct)/(n1*c+n2*ct);rp=(n2*c-n1*ct)/(n2*c+n1*ct)
    R=.5*(rs**2+rp**2)
    return R,ir,unit(eta*i+(eta*c-ct)*n)


def bilinear(p,q):
    x,y=q-.5;h,w=p.shape[:2]
    assert 0<=x<=w-1 and 0<=y<=h-1,(q,p.shape)
    a,b=int(math.floor(x)),int(math.floor(y))
    u,v=x-a,y-b
    an,bn=min(w-1,a+1),min(h-1,b+1)
    return ((1-u)*(1-v)*p[b,a,:3].astype(float)+u*(1-v)*p[b,an,:3].astype(float)+
        (1-u)*v*p[bn,a,:3].astype(float)+u*v*p[bn,an,:3].astype(float))


def escape(d,values,rot):
    if values is None:return np.zeros(3)
    u=0. if d[0]==d[2]==0. else ((math.atan2(d[0],-d[2])+math.radians(rot))/(2*math.pi)+.5)%1.
    v=math.acos(np.clip(d[1],-1,1))/math.pi
    h,w=values.shape[:2]
    return values[min(h-1,int(v*h)),min(w-1,int(u*w))].astype(float)


def trace(a,picture,base,p,n,d,lo,hi,eye,Rcam,values,rot,pix,stats,cap):
    l=a['calibrated_lens'];opts=a['options'];glass=a['glass'];ior=glass['ior'];alpha=np.array(glass['absorption_per_scene_unit'])
    def exterior(point,direction):
        if direction[2]>0.:
            t=(ZSCREEN-point[2])/direction[2]
            if t>=0.:
                q=point+direction*t
                if np.all(abs(q[:2])<=HALF):
                    local=Rcam.T@(q-eye)
                    ideal=np.array([l['cx_px'],l['cy_px']])+l['focal_px']*local[:2]/local[2]
                    target=forward(l,ideal)
                    stats['photo']+=1
                    stats['max_displacement']=max(stats['max_displacement'],float(np.linalg.norm(target-pix)))
                    if ior==1.:
                        np.testing.assert_allclose(target,pix,rtol=0.,atol=2e-9)
                        return base,base
                    return bilinear(picture,target),base
        assert ior!=1.,'neutral profile must hit declared screen'
        stats['escape']+=1
        e=escape(direction,values,rot)
        return e,e
    d=unit(d);power,reflected,transmitted=split(d,n,1.,ior)
    result=np.zeros(3);wrong=np.zeros(3)
    if power:
        e,b=exterior(p,reflected);result+=power*e;wrong+=power*b
    if transmitted is None:return result,wrong
    through=np.full(3,1-power);direction=transmitted
    for _ in range(1000):
        if max(through*cap)<1e-12:break
        q,nn,length=interior_box(p,direction,lo,hi)
        through*=np.exp(-alpha*length)
        if max(through*cap)<1e-12:break
        frac,reflect,transmit=split(direction,nn,ior,1.)
        if transmit is not None and frac<1.:
            e,b=exterior(q,transmit)
            result+=through*(1-frac)*e;wrong+=through*(1-frac)*b
        else:stats['tir']+=1
        through*=frac;p=q;direction=reflect
    else:raise AssertionError('independent optical tail did not converge')
    return result,wrong


def oracle(a,plate,frame,values,rot):
    d,pixels=local_rays(a);g=a['options']['pixel_grid'];h,w=plate.shape[:2]
    Rcam=camera_matrix(ANGLES)
    eye=np.array([-.125+.25*(frame-100)/4.,0,0])
    d=d@Rcam.T
    samples=a['shutter']['samples']
    taps=np.linspace(-.5+.5/samples,.5-.5/samples,samples) if samples>1 else [0.]
    out=np.zeros_like(plate,dtype=float);wrong=np.zeros_like(out)
    covered=np.zeros((h,w),bool)
    stats=dict(primary_hits=0,photo=0,escape=0,tir=0,max_displacement=0.)
    cap=np.maximum(plate[...,:3].max(axis=(0,1)),values.max(axis=(0,1)) if values is not None else 0.)
    # Vector mask for primary occupancy, then trace only actual glass samples.
    for tap in taps:
        center=BOX+[-.125+.25*(frame+tap-100)/4.,0,0]
        lo=center-SIZE/2;hi=center+SIZE/2
        with np.errstate(divide='ignore',invalid='ignore'):
            t1=(lo-eye)/d;t2=(hi-eye)/d
            near=np.min(np.stack([t1,t2]),axis=0).max(axis=-1)
            far=np.max(np.stack([t1,t2]),axis=0).min(axis=-1)
        mask=(near<=far)&(near>=.1)
        stats['primary_hits']+=int(mask.sum())
        covered|=np.any(mask,axis=(2,3))
        # Original camera pixel is constant across every unoccupied sample.
        out[...,:3]+=plate[...,:3].astype(float)*g*g;wrong[...,:3]+=plate[...,:3].astype(float)*g*g
        for y,x,sy,sx in np.argwhere(mask):
            ray=d[y,x,sy,sx];hit=primary_box(eye,ray,lo,hi)
            assert hit is not None
            p,n=hit;base=plate[y,x,:3].astype(float)
            r,b=trace(a,plate,base,p,n,ray,lo,hi,eye,Rcam,values,rot,pixels[y,x,sy,sx],stats,cap)
            out[y,x,:3]+=r-base;wrong[y,x,:3]+=b-base
    ans=plate.copy();bad=plate.copy()
    ans[...,:3]=np.where(covered[...,None],out[...,:3]/(g*g*samples),plate[...,:3])
    bad[...,:3]=np.where(covered[...,None],wrong[...,:3]/(g*g*samples),plate[...,:3])
    return ans,bad,covered,stats


def verify_oracle(a,pictures,plates,r,values,rot,first=FIRST):
    records=[]
    for i,picture in enumerate(pictures):
        expected,wrong,covered,count=oracle(a,plates[i],first+i,values,rot)
        native=r['frame_stats'][i]['stats']
        err=float(np.max(abs(picture.astype(float)-expected.astype(float))))
        ulp=float(np.max(np.spacing(expected[...,:3])))
        assert err<=native['max_omitted_absolute_rgb']+ulp+4e-7,(i,err,native)
        np.testing.assert_array_equal(picture[~covered].view('u4'),plates[i][~covered].view('u4'))
        assert native['glass_primary_hits']==count['primary_hits']>0
        assert native['photo_screen_hits']>0 and native['max_photo_displacement_px']>0.1
        assert native['total_internal_reflections']>0
        assert native['max_omitted_absolute_rgb']<=a['glass']['max_absolute_error']
        np.testing.assert_array_equal(picture[...,3],plates[i][...,3])
        records.append(dict(frame=first+i,max_abs=err,wrong_unrefracted_plate_max_abs=float(np.max(abs(picture.astype(float)-wrong))),
            exact_untouched_original_pixels=int((~covered).sum()),independent_infinite_tail_counts=count,native_stats=native))
    assert max(x['wrong_unrefracted_plate_max_abs'] for x in records)>.02
    return records


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True)
    w,h=32,24;plates=[plate_values(f,w,h) for f in range(FIRST,FIRST+3)]
    source=out/'original';manifest,digest=write_sequence(source,plates)
    values=dome_values();rot=17.;probe=probe_file(out/'escape-dome.exr',values,4,rot)
    a=authored(source,digest,out/'glass-shot',w,h,probe,grid=2,samples=4)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pics,replay=verify_package(k,r,out/'glass-shot',plates,manifest)
        report['frames']=verify_oracle(a,pics,plates,r,values,rot)
        report['timeline']=replay
        provenance=json.loads((out/'glass-shot'/'provenance.json').read_text())
        assert provenance['original_immutable_through_all_taps'] and provenance['arbitrary_background_over'] is False
        assert all(row['screen_support']['cells']==64 for row in provenance['frame_plan'])
        report['screen_certificate']=[row['screen_support'] for row in provenance['frame_plan']]
        # Independently project dense known screen points and verify the
        # enclosing continuous native receipt (certificate is not inferred
        # from this finite sampling).
        Rcam=camera_matrix(ANGLES);l=a['calibrated_lens']
        y,x=np.mgrid[-HALF[1]:HALF[1]:41j,-HALF[0]:HALF[0]:41j]
        points=np.stack([x,y,np.full_like(x,ZSCREEN)],-1)
        for row in provenance['frame_plan']:
            eye=np.asarray(row['camera_at_center']['eye']);local=(points-eye)@Rcam
            ideal=np.array([l['cx_px'],l['cy_px']])+l['focal_px']*local[...,:2]/local[...,2,None]
            q=forward(l,ideal);lo,hi=np.array(row['screen_support']['distorted_pixel_bounds'])
            assert np.all(q>=lo) and np.all(q<=hi) and np.all(lo>=.5) and np.all(hi<=[w-.5,h-.5])

        for i in range(3):
            with exr.File(str(out/'glass-shot'/fname(FIRST+i))) as f:assert 'Certified closed convex Fresnel/Beer optical geometry' in f.header()['comments']
        # Neutral actual optical geometry must not blur or alter the
        # photographed raster, even with grid 2 and four shutter taps.
        neutral=authored(source,digest,out/'neutral',w,h,None,grid=2,samples=4,neutral=True)
        nr=k.call(C,**neutral)
        for i,p in enumerate(plates):
            np.testing.assert_array_equal(read(out/'neutral'/fname(FIRST+i)).view('u4'),p.view('u4'))
            assert nr['frame_stats'][i]['stats']['unbent_photo_checks']>0
        report['neutral_exact_words']=sum(p.size for p in plates)
        # Centered zero lens must not change pinhole glass ray/projection
        # arithmetic. Both operate on the exact same original. One exposure
        # suffices for this separate compatibility witness.
        one=out/'pinhole-original';m1,d1=write_sequence(one,plates[:1])
        pa=authored(one,d1,out/'pinhole',w,h,probe,grid=2,samples=1)
        pa['registration']='per_frame_frozen_pinhole';pa.pop('calibrated_lens')
        ca=copy.deepcopy(pa);ca['output_dir']=str(out/'centered-zero-lens')
        ca['registration']='per_frame_frozen_brown_conrady';ca['calibrated_lens']=calibration(w,h,neutral=True)
        k.call(C,**pa);k.call(C,**ca)
        np.testing.assert_array_equal(read(out/'pinhole'/fname(FIRST)).view('u4'),read(out/'centered-zero-lens'/fname(FIRST)).view('u4'))
        report['neutral_centered_lens_exact_pinhole_words']=plates[0].size
        black=authored(one,d1,out/'explicit-black-glass',w,h,None,grid=2,samples=1)
        br=k.call(C,**black)
        bp=read(out/'explicit-black-glass'/fname(FIRST))
        report['explicit_black_escape']=verify_oracle(black,[bp],plates[:1],br,None,0.)[0]
        bs=br['frame_stats'][0]['stats']
        assert bs['explicit_black_escape_rays']>0 and bs['hdr_escape_rays']==0



        def fail(name,b,needle):
            dst=out/f'refused-{name}';b=dict(b,output_dir=str(dst))
            try:k.call(C,**b)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not dst.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b['options']['photo_plane']['half_size']=[3.9,2.5];fail('whole-screen-unknown',b,'full finite photo screen')
        b=copy.deepcopy(a);b['options']['photo_plane']['center'][2]=3.25;b['options']['photo_plane']['half_size']=[1.2,.75];fail('screen-intersects',b,'entire closed glass')
        b=copy.deepcopy(a);b['options']['outside_screen']='explicit_black';fail('escape-conflict',b,'outside_screen')
        b=copy.deepcopy(a);b['calibrated_lens']['focal_px']*=1.01;fail('focal-mismatch',b,'focal_length')
        b=copy.deepcopy(a);b['glass']['max_segments']=1;b['glass']['max_absolute_error']=1e-12;fail('insufficient-tail',b,'remaining absolute HDR radiance')
        b=copy.deepcopy(a);b['scene']['nodes'].append(copy.deepcopy(b['scene']['nodes'][0]));fail('mixed-geometry',b,'exactly one convex')
        b=copy.deepcopy(a);b['scene']['materials'][0]['double_sided']=True;fail('invalid-sidedness',b,'one-sided')
        b=copy.deepcopy(a);b['photographic_proxies']={};fail('mixed-proxy',b,'unknown argument')
        negative=plates[0].copy();negative[0,0,1]=-.02;ns=out/'negative-source';_,nd=write_sequence(ns,[negative])
        b=authored(ns,nd,out/'negative-result',w,h,probe);fail('nonphysical-source',b,'nonnegative scene-linear')
        # Previous master and reviewed source files stay unchanged.
        published={f:sha(f) for f in (out/'glass-shot').iterdir()}
        try:k.call(C,**a)
        except KimoError:
            assert published=={f:sha(f) for f in (out/'glass-shot').iterdir()}
        else:raise AssertionError('overwrote verified glass shot')
        assert all(sha(source/x['file'])==x['sha256'] for x in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

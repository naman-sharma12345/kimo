#!/usr/bin/env python3
"""Independent analytic nonplanar photographic-proxy / virtual transport.

Native source geometry contains no renderer proxy pass. The oracle intersects
known finite planes in world coordinates, calculates each real-only and
inserted-light segment analytically, and resolves actual physical GGX or
photographic differential samples. No native triangle or material evaluation
participates in expected results.
"""
import argparse
import copy
from dataclasses import dataclass, replace
import json
import math
from pathlib import Path
import numpy as np
import OpenEXR as exr

from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import calibration, apply, inverse
from scene_registered_probe_reference import directions, map_values, probe_file
from scene_registered_sequence_reference import (
    Kimo, KimoError, FIRST, N, D, fname, mat, plate_pixels, read, request, sha,
    verify_package, write_sequence,
)

C = 'render_scene3d_registered_composite_sequence'
AMBIENT = np.array([.37, .22, .51])
COLOR = np.array([.61, .23, .095])
METAL, ROUGH = .22, .56
DIR = np.array([-.5,.25,-1.]); DIR /= np.linalg.norm(DIR)
RAD = np.array([3.,1.61,2.41])
POINT = np.array([.875,-.5,1.])
INTENSITY = np.array([4.25,3.1,2.25])
TAPS = [-.375,-.125,.125,.375]
TIMES = [100*D/N,104*D/N]


@dataclass(frozen=True)
class Patch:
    name: str
    role: str
    bounds: tuple
    z: float
    slope: float = 0.

    @property
    def normal(self):
        n = np.array([self.slope,0.,-1.])
        return n/np.linalg.norm(n)

    def moved(self, x):
        x0,x1,y0,y1 = self.bounds
        return replace(self,bounds=(x0+x,x1+x,y0,y1))


# The two real facets meet at x=0, but have different geometric normals.
# The real blocker is a known foreground photographed proxy;
# its coincident virtual twin tests priority at *exact* triangle depth ties.
LEFT=Patch('left-fold','receiver',(-2.25,0.,-1.5,1.5),4.,.5)
RIGHT=Patch('right-fold','receiver',(0.,2.25,-1.5,1.5),4.,-.25)
WALL=Patch('wall','holdout',(-.125,.625,-1.25,-.125),2.)
CG=Patch('moving-cg','virtual',(-1.,.875,-.75,.75),2.5)
TWIN=replace(WALL,name='tie-virtual',role='virtual')
BEYOND=Patch('past-the-point-emitter','holdout',(.875,1.625,-1.,-.25),.5)
PLANE=Patch('legacy-plane','plane',(-4.,4.,-3.,3.),4.5)
SHAPES=[CG,TWIN,LEFT,RIGHT,WALL,BEYOND]  # virtual first intentionally


def geometry(patch,world_x=0.):
    x0,x1,y0,y1=patch.bounds
    n=patch.normal
    t=np.array([1.,0.,patch.slope]);t/=np.linalg.norm(t)
    vertices=[dict(position=[x,y,patch.z+patch.slope*x],normal=n.tolist(),
                   uv=[u,v],tangent=[*t.tolist(),-1])
        for x,y,u,v in [(x0,y0,0.,0.),(x1,y0,1.,0.),(x1,y1,1.,1.),(x0,y1,0.,1.)]]
    return dict(kind='stream',stream=dict(vertices=vertices,indices=[[0,2,1],[0,3,2]]))


def authored(source,digest,out,probe,plane=False,virtual=True):
    a=request(source,digest,out)
    shapes = SHAPES if virtual else [LEFT,RIGHT,WALL,BEYOND]
    a['scene']['sources']=[geometry(p) for p in shapes]
    a['scene']['materials']=[dict(mat(),albedo=COLOR.tolist(),metallic=METAL,roughness=ROUGH,double_sided=True),
                             dict(mat(),albedo=[0.,0.,0.],double_sided=True)]
    a['scene']['nodes']=[dict(source=i,material=0 if p.role=='virtual' else 1,world=matrix(0,0,0)) for i,p in enumerate(shapes)]
    a['scene']['lights']=[dict(kind='directional',travel_direction=[.5,-.25,1.],radiance=RAD.tolist()),
        dict(kind='point',position=POINT.tolist(),intensity=INTENSITY.tolist(),min_distance=.1)]
    a['scene']['camera'].update(eye=[0.,0.,0.],sensor_height=1.,focal_length=1.)
    a['animation']=dict(camera=dict(eye=dict(times=TIMES,values=[[-.1875,0,0],[.3125,0,0]])))
    if virtual:
        a['animation']['nodes']=[dict(node=0,translation=dict(times=TIMES,values=[[-.125,0,0],[.375,0,0]]))]
    a['options']['ambient_irradiance']=AMBIENT.tolist()
    if plane:
        a['options']['receiver']=dict(center=[0,0,PLANE.z],normal=[0,0,-1],u_axis=[1,0,0],half_size=[4,3])
    else:
        a['options'].pop('receiver')
    a['photographic_proxies']=dict(include_planar_receiver=plane,
        nodes=[dict(node=i,role=p.role) for i,p in enumerate(shapes) if p.role!='virtual'])
    if probe is not None:a['reviewed_environment']=probe
    return a


def unit(d):
    return d/np.linalg.norm(d,axis=-1,keepdims=True)


def hit(p,o,d):
    # Entire finite rectangle/affine plane analytically; no triangulation
    # or native barycentric/ray math is involved.
    with np.errstate(divide='ignore',invalid='ignore'):
        t=(p.z+p.slope*o[...,0]-o[...,2])/(d[...,2]-p.slope*d[...,0])
        q=o+d*t[...,None]
    x0,x1,y0,y1=p.bounds
    ok=(q[...,0]>=x0)&(q[...,0]<=x1)&(q[...,1]>=y0)&(q[...,1]<=y1)&np.isfinite(t)
    return t,ok


def closest(shapes,o,d,allowed,near):
    shape=d.shape[:-1]
    best=np.full(shape,4e9);idx=np.full(shape,-1,int)
    for i,p in enumerate(shapes):
        if not allowed(p):continue
        t,ok=hit(p,o,d)
        yes=ok&(t>=near)&(t<best)
        best=np.where(yes,t,best);idx=np.where(yes,i,idx)
    return best,idx


def blocked(shapes,o,d,end,selected,allowed):
    vis=np.zeros(d.shape[:-1],bool)
    for i,p in enumerate(shapes):
        if not allowed(p):continue
        t,ok=hit(p,o,d)
        vis|=ok&(t>1e-9)&(t<=end)&(selected!=i)
    return vis


def lattice(lens,grid):
    h,w=lens['height'],lens['width'];y,x,sy,sx=np.indices((h,w,grid,grid))
    q=inverse(lens,np.stack([x+(sx+.5)/grid,y+(sy+.5)/grid],axis=-1))
    xy=(q-[lens['cx_px'],lens['cy_px']])/lens['focal_px']
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1)


def oracle(frame,plate,lens,probe_beams,grid=2,plane=False,virtual=True,wrong_baseline=False,wrong_infinite_point=False):
    d=lattice(lens,grid);shape=d.shape[:-1]
    o=np.broadcast_to([-.1875+.5*(frame-100)/4.,0.,0.],d.shape)
    out=np.zeros(plate.shape[:2]+(3,));untouched=np.ones(out.shape,bool)
    receipt={k:0 for k in ['mesh_receiver_subsamples','mesh_holdout_subsamples','mesh_occluded_cgi_subsamples',
                            'mesh_cgi_depth_ties','plane_differential_subsamples','real_reference_light_rays',
                            'real_reference_blocked_rays','insert_light_rays','insert_blocked_rays']}
    for tap in TAPS:
        shapes=[CG.moved(-.125+.5*(frame+tap-100)/4.),TWIN,LEFT,RIGHT,WALL,BEYOND] if virtual else [LEFT,RIGHT,WALL,BEYOND]
        if plane:shapes.append(PLANE)
        rt,ri=closest(shapes,o,d,lambda p:p.role in ('receiver','holdout'),.1)
        vt,vi=closest(shapes,o,d,lambda p:p.role=='virtual',.1)
        pt,pi=closest(shapes,o,d,lambda p:p.role=='plane',.1)
        real=(ri>=0)&(rt<=vt)&(rt<=pt)
        fg=(vi>=0)&(vt<rt)&(vt<pt)
        planar=(pi>=0)&~real&~fg
        chosen=np.where(real,ri,np.where(fg,vi,np.where(planar,pi,-1)))
        depth=np.where(real,rt,np.where(fg,vt,np.where(planar,pt,2.5)))
        pos=o+depth[...,None]*d
        normal=np.zeros(d.shape);normal[...,2]=-1.
        hold=np.zeros(shape,bool);rec=planar.copy()
        for i,p in enumerate(shapes):
            normal=np.where((chosen==i)[...,None],p.normal,normal)
            if p.role=='holdout':hold|=(chosen==i)
            if p.role=='receiver':rec|=(chosen==i)
        receipt['mesh_receiver_subsamples']+=int((real&rec).sum())
        receipt['mesh_holdout_subsamples']+=int(hold.sum())
        receipt['mesh_occluded_cgi_subsamples']+=int((real&(vi>=0)).sum())
        receipt['mesh_cgi_depth_ties']+=int((real&(vi>=0)&(rt==vt)).sum())
        receipt['plane_differential_subsamples']+=int(planar.sum())
        ref=np.broadcast_to(AMBIENT,d.shape).copy();new=ref.copy()
        rgb=np.broadcast_to(AMBIENT*COLOR*(1-METAL)/math.pi,d.shape).copy()
        view=unit(-d)
        delta=POINT-pos;dist=np.linalg.norm(delta,axis=-1)
        beam_args=[(np.broadcast_to(DIR,d.shape),np.broadcast_to(RAD,d.shape),np.full(shape,4e9)),
                   (unit(delta),INTENSITY/np.maximum(dist,.1)[...,None]**2,np.full(shape,4e9) if wrong_infinite_point else dist)]
        beam_args += [(np.broadcast_to(l,d.shape),np.broadcast_to(e,d.shape),np.full(shape,4e9))
                      for l,e in probe_beams]
        for direction,e,end in beam_args:
            cosine=np.maximum((normal*direction).sum(-1),0.)
            energy=e*cosine[...,None]
            active=np.any(energy!=0.,axis=-1)
            realblocked=blocked(shapes,pos,direction,end,chosen,lambda p:p.role in ('receiver','holdout'))
            cgblocked=blocked(shapes,pos,direction,end,chosen,lambda p:p.role=='virtual')
            receipt['real_reference_light_rays']+=int((rec&active).sum())
            receipt['real_reference_blocked_rays']+=int((rec&active&realblocked).sum())
            receipt['insert_light_rays']+=int((rec&active&~realblocked).sum())
            receipt['insert_blocked_rays']+=int((rec&active&~realblocked&cgblocked).sum())
            ref+=np.where((~realblocked|wrong_baseline)[...,None],energy,0.)
            new+=np.where((~realblocked&~cgblocked)[...,None],energy,0.)
            # Independent Cook-Torrance GGX for ordinary virtual foreground.
            # FG patches all face -Z; non-FG results are discarded.
            nv=np.maximum((normal*view).sum(-1,keepdims=True),1e-12)
            half=unit(direction+view);nh=np.maximum((normal*half).sum(-1,keepdims=True),0.)
            vh=np.clip((view*half).sum(-1,keepdims=True),0.,1.)
            a2=ROUGH**4;f0=.04*(1-METAL)+COLOR*METAL;fr=f0+(1-f0)*(1-vh)**5
            nd=a2/(math.pi*(1+nh**2*(a2-1))**2)
            nl=cosine[...,None]
            gg=.5/np.maximum(nl*np.sqrt(nv*nv*(1-a2)+a2)+nv*np.sqrt(nl*nl*(1-a2)+a2),1e-12)
            b=(1-METAL)*(1-fr)*COLOR/math.pi + fr*nd*gg
            rgb+=np.where((~realblocked&~cgblocked)[...,None],b*energy,0.)
        ratio=np.divide(new,ref,out=np.ones_like(ref),where=ref!=0.)
        ratio=np.where(rec[...,None],ratio,1.)
        p=plate[:,:,None,None,:3]
        lin=np.where(fg[...,None],rgb,p*ratio)
        out+=lin.sum(axis=(2,3))
        untouched&=np.all(~fg[...,None]&(ratio==1.),axis=(2,3))
    result=plate.copy();result[...,:3]=np.where(untouched,plate[...,:3],out/(len(TAPS)*grid**2))
    return result,receipt


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True)
    values=map_values();probe=probe_file(out/'dome.exr',values,4,-18.)
    beams=directions(values,4,-18.)
    plates=[plate_pixels(f,32,24) for f in range(FIRST,FIRST+3)]
    for p in plates:p[0,0,:3]=[-0.,np.finfo('f4').tiny,50000.]
    src=out/'original';manifest,digest=write_sequence(src,plates)
    l=calibration(32,24);a=apply(authored(src,digest,out/'mesh-shot',probe),l)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,frames=[],refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pictures,replay=verify_package(k,r,out/'mesh-shot',plates,manifest)
        provenance=json.loads((out/'mesh-shot'/'provenance.json').read_text())
        assert provenance['photographic_proxies']==a['photographic_proxies'] and 'receiver' not in provenance['options']
        assert 'real-only visible' in provenance['environment_stats']['receiver']
        assert provenance['environment_stats']==r['environment_stats']
        report['timeline']=replay
        for i,(picture,plate) in enumerate(zip(pictures,plates)):
            frame=FIRST+i
            expected,stats=oracle(frame,plate,l,beams)
            wrong,_=oracle(frame,plate,l,beams,wrong_baseline=True)
            infinite,_=oracle(frame,plate,l,beams,wrong_infinite_point=True)
            np.testing.assert_allclose(picture,expected,rtol=0.,atol=2e-6)
            native=r['frame_stats'][i]['stats'];actual=native['photographic_proxies']
            assert actual['real_primary_queries']+actual['virtual_primary_queries']+actual['real_reference_light_rays']+actual['insert_light_rays']+native['foreground_shadow_rays']<=native['planned_rays']
            for name,count in stats.items():assert actual[name]==count,(frame,name,actual[name],count)
            unmatched=np.all(expected.view('u4')==plate.view('u4'),axis=-1)
            np.testing.assert_array_equal(picture[unmatched].view('u4'),plate[unmatched].view('u4'))
            assert stats['mesh_cgi_depth_ties'] and stats['insert_blocked_rays'] and stats['real_reference_blocked_rays']
            report['frames'].append(dict(frame=frame,max_abs=float(np.max(abs(picture.astype(float)-expected))),
                wrong_legacy_baseline_max_abs=float(np.max(abs(picture.astype(float)-wrong))),
                wrong_infinite_point_max_abs=float(np.max(abs(picture.astype(float)-infinite))),
                exact_original_pixels=int(unmatched.sum()),stats=actual))
        assert max(x['wrong_legacy_baseline_max_abs'] for x in report['frames'])>.05
        assert max(x['wrong_infinite_point_max_abs'] for x in report['frames'])>.01

        # Actual no-CG identity despite blocked real illumination.
        no=apply(authored(src,digest,out/'real-only',probe,virtual=False),l)
        nr=k.call(C,**no)
        for i,p in enumerate(plates):
            q=read(out/'real-only'/fname(FIRST+i));np.testing.assert_array_equal(q.view('u4'),p.view('u4'))
        report['reference_only_exact_words']=sum(p.size for p in plates)
        assert sum(f['stats']['photographic_proxies']['real_reference_blocked_rays'] for f in nr['frame_stats'])>0
        # Include the optional existing analytic plane in the same differential
        # reference, rather than double darkening its photographed shadows.
        with_plane=apply(authored(src,digest,out/'mesh-and-plane',probe,plane=True),l)
        pr=k.call(C,**with_plane)
        for i,p in enumerate(plates):
            expected,stats=oracle(FIRST+i,p,l,beams,plane=True)
            np.testing.assert_allclose(read(out/'mesh-and-plane'/fname(FIRST+i)),expected,rtol=0.,atol=2e-6)
            assert pr['frame_stats'][i]['stats']['photographic_proxies']['plane_differential_subsamples']==stats['plane_differential_subsamples']>0
        report['mesh_plus_plane']=True
        rp=apply(authored(src,digest,out/'real-only-and-plane',probe,plane=True,virtual=False),l)
        rr=k.call(C,**rp)
        for i,p in enumerate(plates):
            np.testing.assert_array_equal(read(out/'real-only-and-plane'/fname(FIRST+i)).view('u4'),p.view('u4'))
        assert sum(f['stats']['photographic_proxies']['plane_differential_subsamples'] for f in rr['frame_stats'])>0
        report['reference_only_mesh_plus_plane_exact_words']=sum(p.size for p in plates)

        def refuse(name,args,needle):
            dest=out/f'refused-{name}';args=dict(args,output_dir=str(dest))
            try:k.call(C,**args)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not dest.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b['photographic_proxies']['nodes'].append(b['photographic_proxies']['nodes'][0]);refuse('duplicate',b,'repeated node')
        b=copy.deepcopy(a);b['photographic_proxies']['nodes'][0]['node']=99;refuse('out-of-range',b,'node index')
        b=copy.deepcopy(a);b['photographic_proxies']['nodes']=[];refuse('empty',b,'1..64')
        b=copy.deepcopy(a);b['animation']['nodes'].append(dict(node=2));refuse('animated-real',b,'static without animation')
        b=copy.deepcopy(a);b['scene']['materials'][1]['double_sided']=False;refuse('one-sided',b,'double_sided')
        b=copy.deepcopy(a);b['options']['receiver']=dict(center=[0,0,4],normal=[0,0,-1],u_axis=[1,0,0],half_size=[4,3]);refuse('ambiguous-plane',b,'forbids options.receiver')
        b=copy.deepcopy(a);b['photographic_proxies']['include_planar_receiver']=True;refuse('missing-plane',b,'receiver')
        b=copy.deepcopy(a);b['photographic_proxies']['nodes'][0]['role']='reflector';refuse('unknown-role',b,'unknown variant')
        b=copy.deepcopy(a);b['cutout_materials']=[dict(material=0,slot=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=False),cutoff=.5)];refuse('cutout-conflict',b,'forbids cutout_materials')
        b=copy.deepcopy(a);b['thin_absorbers']=[dict(material=0,normal_optical_depth=[.1,.2,.3])];refuse('sheet-conflict',b,'forbids cutout_materials')
        published={f:sha(f) for f in (out/'mesh-shot').iterdir()}
        try:k.call(C,**a)
        except KimoError:
            assert published=={f:sha(f) for f in (out/'mesh-shot').iterdir()}
        else:raise AssertionError('overwrote a published mesh shot')
        assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

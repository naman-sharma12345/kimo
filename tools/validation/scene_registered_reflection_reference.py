#!/usr/bin/env python3
"""Independent actual off-camera mirror paths, true reflected-view GGX,
known photographed-reference replacement and real/virtual geometric ties.
Expected values use finite analytic planes, explicit spherical cells and
the independent calibrated pixel solver, never native ray/shading code."""
import argparse
import copy
from dataclasses import dataclass,replace
import json
import math
from pathlib import Path
import numpy as np
import OpenEXR as exr

from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import calibration,apply,inverse
from scene_registered_probe_reference import directions,probe_file
from scene_registered_glass_reference import escape
from scene_registered_sequence_reference import Kimo,KimoError,FIRST,N,D,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_texture_reference import reviewed_tiff

C='render_scene3d_registered_composite_sequence'
RHO=np.array([.45,.61,.72])
AMBIENT=np.array([.32,.37,.43])
DIR=np.array([1.4,-.12,1.]);DIR/=np.linalg.norm(DIR)
RAD=np.array([2.8,2.2,1.65])
POINT=np.array([2.1,-.4,2.3]);INT=np.array([3.9,3.1,4.7])
COLOR=np.array([.66,.24,.095]);METAL=.62;ROUGH=.36


@dataclass(frozen=True)
class Patch:
    name:str
    role:str
    bounds:tuple
    z:float
    front:int=1  # +Z normal, double-sided
    def moved(self,x):
        a,b,c,d=self.bounds
        return replace(self,bounds=(a+x,b+x,c,d))


MIRROR=Patch('mirror','reflection_receiver',(-1.55,1.55,-1.15,1.15),3.,-1)
MAIN=Patch('offcamera','virtual',(.93,2.42,-1.35,1.35),1.25)
BLOCK=Patch('real-block','holdout',(.72,1.05,-.85,-.36),2.125)
TIE=Patch('real-tie','holdout',(1.0,1.35,.22,.62),1.625)
VTIE=replace(TIE,name='virtual-tie',role='virtual')
DIRECT=Patch('direct-fg','virtual',(-.82,-.25,-.55,.1),2.,-1)
UNKNOWN=Patch('unknown-far-reference','holdout',(.85,2.65,-1.8,1.8),.875)
SHAPES=[MAIN,VTIE,DIRECT,MIRROR,BLOCK,TIE]  # virtual nodes intentionally first


def dome_values():
    y,x=np.mgrid[:4,:8]
    return np.stack([.18+.1*x,.14+.09*y,.2+.07*((x*3+y)%7)],-1).astype('f4')


def plate_values(frame,w,h):
    y,x=np.mgrid[:h,:w]
    q=np.stack([1.1+.031*x+.017*(y%5),1.3+.019*y, .8+.09*((x+2*y+frame)%5),np.ones_like(x)],-1).astype('f4')
    q[0,0,:3]=[-0.,np.finfo('f4').tiny,20.]
    return q


def stream(p):
    x0,x1,y0,y1=p.bounds
    vertices=[dict(position=[x,y,p.z],normal=[0,0,p.front],uv=[u,v],tangent=[1,0,0,p.front]) for x,y,u,v in [(x0,y0,0,0),(x1,y0,1,0),(x1,y1,1,1),(x0,y1,0,1)]]
    faces=[[0,1,2],[0,2,3]] if p.front==1 else [[0,2,1],[0,3,2]]
    return dict(kind='stream',stream=dict(vertices=vertices,indices=faces))


def authored(src,digest,dest,w,h,probe,grid=2,samples=4,rate=(N,D),only_real=False,only_offcamera=False):
    shapes=[MIRROR,BLOCK,TIE] if only_real else [MAIN,MIRROR] if only_offcamera else SHAPES
    s=dict(sources=[stream(p) for p in shapes],nodes=[dict(source=i,material=0 if p.role=='virtual' else 1,world=matrix(0,0,0)) for i,p in enumerate(shapes)],
        materials=[dict(mat(),albedo=COLOR.tolist(),metallic=METAL,roughness=ROUGH,double_sided=True),dict(mat(),albedo=[0]*3,double_sided=True)],
        lights=[dict(kind='directional',travel_direction=(-DIR).tolist(),radiance=RAD.tolist()),
                dict(kind='point',position=POINT.tolist(),intensity=INT.tolist(),min_distance=.1)],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    times=[100*rate[1]/rate[0],104*rate[1]/rate[0]]
    animation=dict(camera=dict(eye=dict(times=times,values=[[-.125,0,0],[.125,0,0]])))
    if not only_real:animation['nodes']=[dict(node=0,translation=dict(times=times,values=[[-.0625,0,0],[.1875,0,0]]))]
    roles=[]
    for i,p in enumerate(shapes):
        if p.role=='virtual':continue
        b=dict(node=i,role=p.role)
        if p.role=='reflection_receiver':b['reflectance_rgb']=RHO.tolist()
        roles.append(b)
    proxies=dict(include_planar_receiver=False,nodes=roles,reflection_reference='reviewed_environment_escape' if probe else 'explicit_black_escape')
    shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=samples) if samples>1 else dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    a=dict(scene=s,animation=animation,options=dict(ambient_irradiance=AMBIENT.tolist(),pixel_grid=grid),photographic_proxies=proxies,
        shutter=shutter,plate_directory=str(src),manifest_sha256=digest,output_dir=str(dest))
    if probe:a['reviewed_environment']=probe
    return apply(a,calibration(w,h))


def lattice(l,g):
    h,w=l['height'],l['width'];y,x,sy,sx=np.indices((h,w,g,g))
    p=np.stack([x+(sx+.5)/g,y+(sy+.5)/g],-1)
    q=inverse(l,p);xy=(q-[l['cx_px'],l['cy_px']])/l['focal_px']
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1)


def unit(v):
    return v/np.maximum(np.linalg.norm(v,axis=-1,keepdims=True),1e-20)


def cast(p,o,d):
    with np.errstate(divide='ignore',invalid='ignore'):
        depth=(p.z-o[...,2])/d[...,2];q=o+depth[...,None]*d
    x0,x1,y0,y1=p.bounds
    yes=(q[...,0]>=x0)&(q[...,0]<=x1)&(q[...,1]>=y0)&(q[...,1]<=y1)&np.isfinite(depth)
    return depth,yes


def closest(shapes,o,d,allowed,near=.1,skip=None):
    best=np.full(d.shape[:-1],4e9);idx=np.full(best.shape,-1,int)
    for i,p in enumerate(shapes):
        if not allowed(p):continue
        t,ok=cast(p,o,d);yes=ok&(t>=near)&(t<best)
        if skip is not None:yes&=skip!=i
        best=np.where(yes,t,best);idx=np.where(yes,i,idx)
    return best,idx


def blocked(shapes,p,d,end,skip):
    vis=np.zeros(d.shape[:-1],bool)
    for i,face in enumerate(shapes):
        t,ok=cast(face,p,d)
        vis|=ok&(t>1e-9)&(t<=end)&(skip!=i)
    return vis


def ggx(shapes,point,incident,selected,probe,wrong_view=None):
    normal=np.zeros(point.shape);normal[...,2]=-np.sign(incident[...,2])
    view=unit(-incident) if wrong_view is None else unit(wrong_view)
    rgb=np.broadcast_to(AMBIENT*COLOR*(1-METAL)/math.pi,point.shape).copy()
    nv=np.maximum((normal*view).sum(-1,keepdims=True),1e-12)
    delta=POINT-point;dist=np.linalg.norm(delta,axis=-1)
    args=[(np.broadcast_to(DIR,point.shape),np.broadcast_to(RAD,point.shape),np.full(dist.shape,4e9)),
          (unit(delta),INT/np.maximum(dist,.1)[...,None]**2,dist)]
    args += [(np.broadcast_to(l,point.shape),np.broadcast_to(e,point.shape),np.full(dist.shape,4e9)) for l,e in probe]
    shadow=np.zeros(dist.shape,int);blocked_count=np.zeros(dist.shape,int)
    a2=ROUGH**4;f0=.04*(1-METAL)+COLOR*METAL
    for l,e,end in args:
        nl=np.maximum((normal*l).sum(-1,keepdims=True),0.)
        active=nl[...,0]>0
        hit=blocked(shapes,point,l,end,selected)
        shadow+=active;blocked_count+=active&hit
        h=unit(l+view);nh=np.maximum((h*normal).sum(-1,keepdims=True),0.)
        vh=np.clip((h*view).sum(-1,keepdims=True),0.,1.)
        fr=f0+(1-f0)*(1-vh)**5
        nd=a2/(math.pi*(1+nh**2*(a2-1))**2)
        gv=.5/np.maximum(nl*np.sqrt(nv*nv*(1-a2)+a2)+nv*np.sqrt(nl*nl*(1-a2)+a2),1e-12)
        b=(1-METAL)*(1-fr)*COLOR/math.pi+fr*nd*gv
        rgb+=np.where((~hit)[...,None],b*e*nl,0.)
    return rgb,shadow,blocked_count


def oracle(a,picture,frame,values,rot,probe):
    l=a['calibrated_lens'];grid=a['options']['pixel_grid'];d=lattice(l,grid)
    h,w=picture.shape[:2];eye=np.array([-.125+.25*(frame-100)/4.,0.,0.])
    o=np.broadcast_to(eye,d.shape)
    samples=a['shutter']['samples'];taps=(-.5+(.5+np.arange(samples))/samples) if samples>1 else [0.]
    out=np.zeros((h,w,3));additive=out.copy();wrong_view=out.copy();touched=np.zeros((h,w),bool)
    fields=['receiver_subsamples','real_reflected_queries','virtual_reflected_queries','real_reference_blocked_subsamples',
            'real_virtual_reflection_depth_ties','unchanged_no_virtual_reflection','replaced_known_reference_subsamples',
            'reviewed_reference_escape_samples','explicit_black_reference_escape_samples','secondary_shadow_rays','secondary_blocked_rays']
    stats={k:0 for k in fields};stats.update(primary_offcamera_hits=0,reflected_offcamera_hits=0)
    real=lambda p:p.role!='virtual';virtual=lambda p:p.role=='virtual'
    for tap in taps:
        shapes=[MAIN.moved(-.0625+.25*(frame+tap-100)/4.),VTIE,DIRECT,MIRROR,BLOCK,TIE]
        rt,ri=closest(shapes,o,d,real);vt,vi=closest(shapes,o,d,virtual)
        fg=(vi>=0)&(vt<rt);mirror=(ri==3)&~fg
        # Only evaluate actual selected primary/secondary geometry; give
        # ignored array elements harmless placeholders instead of overflow.
        primary_p=o+np.where(fg,vt,2.)[...,None]*d
        fg_rgb,_,_=ggx(shapes,primary_p,d,vi,probe)
        stats['primary_offcamera_hits']+=int((fg&(vi==0)).sum())
        md=np.where(mirror,rt,3.);mp=o+md[...,None]*d
        reflected=unit(d*np.array([1.,1.,-1.]))
        bt,bi=closest(shapes,mp,reflected,real,near=1e-8,skip=ri)
        it,ii=closest(shapes,mp,reflected,virtual,near=1e-8)
        unchanged_no_virtual=mirror&(ii<0)
        blocked_real=mirror&(ii>=0)&(bi>=0)&(bt<=it)
        ties=blocked_real&(bt==it)
        modified=mirror&(ii>=0)&((bi<0)|(it<bt))
        assert not (modified&(bi>=0)).any(),'fixture accidentally hides unknown reference behind virtual'
        stats['receiver_subsamples']+=int(mirror.sum())
        stats['real_reflected_queries']+=int(mirror.sum());stats['virtual_reflected_queries']+=int(mirror.sum())
        stats['unchanged_no_virtual_reflection']+=int(unchanged_no_virtual.sum())
        stats['real_reference_blocked_subsamples']+=int(blocked_real.sum())
        stats['real_virtual_reflection_depth_ties']+=int(ties.sum())
        stats['replaced_known_reference_subsamples']+=int(modified.sum())
        stats['reviewed_reference_escape_samples' if values is not None else 'explicit_black_reference_escape_samples']+=int(modified.sum())
        stats['reflected_offcamera_hits']+=int((modified&(ii==0)).sum())
        sp=mp+np.where(modified,it,1.)[...,None]*reflected
        specular,shadows,blocks=ggx(shapes,sp,reflected,ii,probe)
        from_wrong_camera,_,_=ggx(shapes,sp,reflected,ii,probe,wrong_view=o-sp)
        stats['secondary_shadow_rays']+=int(shadows[modified].sum());stats['secondary_blocked_rays']+=int(blocks[modified].sum())
        reference=np.zeros_like(sp)
        for index in np.argwhere(modified):
            key=tuple(index);reference[key]=escape(reflected[key],values,rot)
        base=picture[:,:,None,None,:3].astype(float)
        ref=reference*RHO
        assert np.all(np.broadcast_to(base,sp.shape)[modified]>=ref[modified])
        virtual_rgb=specular*RHO
        correct=base-ref+virtual_rgb
        out+=np.where(fg[...,None],fg_rgb,np.where(modified[...,None],correct,base)).sum(axis=(2,3))
        additive+=np.where(fg[...,None],fg_rgb,np.where(modified[...,None],base+virtual_rgb,base)).sum(axis=(2,3))
        wrong_view+=np.where(fg[...,None],fg_rgb,np.where(modified[...,None],base-ref+from_wrong_camera*RHO,base)).sum(axis=(2,3))
        touched|=np.any(fg|modified,axis=(2,3))
    def final(p):
        z=picture.copy();z[...,:3]=np.where(touched[...,None],p/(samples*grid*grid),picture[...,:3]);return z
    return final(out),final(additive),final(wrong_view),touched,stats


def verify_oracle(a,pictures,plates,r,values,rot,probe,first=FIRST):
    results=[]
    for i,picture in enumerate(pictures):
        expected,wrong,view,touched,stats=oracle(a,plates[i],first+i,values,rot,probe)
        np.testing.assert_allclose(picture,expected,rtol=0.,atol=2e-6)
        np.testing.assert_array_equal(picture[~touched].view('u4'),plates[i][~touched].view('u4'))
        native=r['frame_stats'][i]['stats'];reflection=native['photographic_proxies']['reflection']
        ps=native['photographic_proxies']
        actual=(ps['real_primary_queries']+ps['virtual_primary_queries']+ps['real_reference_light_rays']+ps['insert_light_rays']+
                reflection['real_reflected_queries']+reflection['virtual_reflected_queries']+
                native['foreground_shadow_rays']+reflection['secondary_shadow_rays'])
        assert actual<=native['planned_rays']
        for name,count in stats.items():
            if name.startswith('primary_offcamera') or name.startswith('reflected_offcamera'):continue
            assert reflection[name]==count,(i,name,reflection[name],count)
        assert stats['primary_offcamera_hits']==0 and stats['reflected_offcamera_hits']>0
        assert stats['real_reference_blocked_subsamples']>0 and stats['real_virtual_reflection_depth_ties']>0
        results.append(dict(frame=first+i,max_abs=float(np.max(abs(picture.astype(float)-expected))),
            wrong_additive_reflection_max_abs=float(np.max(abs(picture.astype(float)-wrong))),
            wrong_original_view_max_abs=float(np.max(abs(picture.astype(float)-view))),
            exact_untouched_original_pixels=int((~touched).sum()),independent=stats,native=reflection))
    assert max(x['wrong_original_view_max_abs'] for x in results)>.005
    if values is not None:assert max(x['wrong_additive_reflection_max_abs'] for x in results)>.02
    return results


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True)
    w,h=32,24;plates=[plate_values(f,w,h) for f in range(FIRST,FIRST+3)]
    src=out/'reviewed-original';manifest,digest=write_sequence(src,plates)
    values=dome_values();rot=-27.;probe=probe_file(out/'reviewed-reference.exr',values,4,rot);beams=directions(values,4,rot)
    a=authored(src,digest,out/'reflected-shot',w,h,probe)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pictures,replay=verify_package(k,r,out/'reflected-shot',plates,manifest)
        report['frames']=verify_oracle(a,pictures,plates,r,values,rot,beams)
        report['timeline']=replay
        prov=json.loads((out/'reflected-shot'/'provenance.json').read_text())
        assert prov['photographic_reflection_contract']['no_recursion_or_hidden_photo_inference']
        assert prov['environment_stats']['optical_reference_cells_retained']
        assert prov['photographic_proxies']==a['photographic_proxies']
        for i in range(3):
            with exr.File(str(out/'reflected-shot'/fname(FIRST+i))) as f:assert 'actual ideal-delta geometric reflection' in f.header()['comments'].lower()
        # No CGI, but real mirror and blockers plus nonzero known HDR.
        neutral=authored(src,digest,out/'real-only',w,h,probe,only_real=True)
        n=k.call(C,**neutral)
        for i,p in enumerate(plates):np.testing.assert_array_equal(read(out/'real-only'/fname(FIRST+i)).view('u4'),p.view('u4'))
        report['no_cgi_exact_original_words']=sum(p.size for p in plates)
        # Explicitly black reference with zero reflectance, actual off-camera
        # geometry present; no reflected queries and original words exact.
        z=authored(src,digest,out/'zero-reflectance',w,h,None,only_offcamera=True)
        z['photographic_proxies']['nodes'][0]['reflectance_rgb']=[0.,0.,0.]
        zr=k.call(C,**z)
        for i,p in enumerate(plates):
            np.testing.assert_array_equal(read(out/'zero-reflectance'/fname(FIRST+i)).view('u4'),p.view('u4'))
            rs=zr['frame_stats'][i]['stats']['photographic_proxies']['reflection']
            assert rs['zero_reflectance_subsamples']>0 and rs['virtual_reflected_queries']==rs['real_reflected_queries']==0
        report['zero_rho_exact_original_words']=sum(p.size for p in plates)
        black=authored(src,digest,out/'explicit-black',w,h,None)
        br=k.call(C,**black)
        report['black_reference']=verify_oracle(black,[read(out/'explicit-black'/fname(FIRST+i)) for i in range(3)],plates,br,None,0.,[])
        assert sum(x['native']['explicit_black_reference_escape_samples'] for x in report['black_reference'])>0

        def fail(name,b,needle):
            dest=out/f'refused-{name}';b=dict(b,output_dir=str(dest))
            try:k.call(C,**b)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not dest.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b['photographic_proxies'].pop('reflection_reference');fail('missing-reference',b,'explicit reflection_reference')
        b=copy.deepcopy(a);b['photographic_proxies']['nodes'][0].pop('reflectance_rgb');fail('missing-rho',b,'explicit reflectance_rgb')
        b=copy.deepcopy(a);b['photographic_proxies']['nodes'][0]['reflectance_rgb']=[1.1,.4,.3];fail('rho-out-of-range',b,'reflectance')
        b=copy.deepcopy(a);b['photographic_proxies']['nodes'][1]['reflectance_rgb']=[.1]*3;fail('rho-on-holdout',b,'only for reflection_receiver')
        b=copy.deepcopy(a);b['photographic_proxies']['reflection_reference']='explicit_black_escape';fail('escape-conflict',b,'reference escape')
        b=copy.deepcopy(a);b['photographic_proxies']['include_planar_receiver']=True
        b['options']['receiver']=dict(center=[0,0,5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[4,4]);fail('analytic-plane',b,'analytic plane')
        b=copy.deepcopy(a)
        si=len(b['scene']['sources']);ni=len(b['scene']['nodes'])
        b['scene']['sources'].append(stream(UNKNOWN));b['scene']['nodes'].append(dict(source=si,material=1,world=matrix(0,0,0)))
        b['photographic_proxies']['nodes'].append(dict(node=ni,role='holdout'));fail('unknown-replaced-real-reference',b,'unknown real-proxy reference radiance')
        insufficient=plates[0].copy();insufficient[...,:3]=0.
        us=out/'insufficient-source';_,ud=write_sequence(us,[insufficient])
        b=authored(us,ud,out/'insufficient-out',w,h,probe);fail('insufficient-photo-component',b,'insufficient nonnegative modeled reference')
        tex=reviewed_tiff(out/'unused-reviewed-texture.tiff',np.ones((2,2,3),'u2')*65535,dict(kind='color',gamut_id=0,transfer='linear'))
        b=copy.deepcopy(a);b['reviewed_textures']=[tex];fail('unbound-texture-profile',b,'untextured opaque virtual')
        published={f:sha(f) for f in (out/'reflected-shot').iterdir()}
        try:k.call(C,**a)
        except KimoError:assert published=={f:sha(f) for f in (out/'reflected-shot').iterdir()}
        else:raise AssertionError('overwrote previous reflected shot')
        assert all(sha(src/x['file'])==x['sha256'] for x in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

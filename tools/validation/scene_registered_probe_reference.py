#!/usr/bin/env python3
"""Actual native registered-shot dome integration. Independent ASWF SDK EXR
author/reader, exact spherical-cell overlap quadrature and independent dense
continuous integration; existing physical rectangle/GGX/gel/cutout oracle.
"""
import argparse,copy,json,math,os
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_absorber_reference import (authored as gel_shot,maps_at,TAU,geometry,solid as cutout_solid,rect,transmission,unit)
from scene_registered_cutout_reference import uv_quad,matrix,AMBIENT,POINT,INTENSITY,AREA_CELLS,AREA_HALF,AREA_RAD,DIRECTION,COLORS,METALS,ROUGHS
from scene_registered_sequence_reference import (Kimo,KimoError,sha,fname,write_sequence,read,request,plate_pixels,verify_package,FIRST,N,D,mat,CHROMA)
C='render_scene3d_registered_composite_sequence'

def probe_file(path,values,bins=8,rotation=0.,tags=None,alpha=None):
    h=dict(compression=exr.NO_COMPRESSION,chromaticities=CHROMA,whiteLuminance=100.,colorInteropID='lin_rec709_scene')
    if tags is not None:
        for k,v in tags.items():
            if v is None:h.pop(k,None)
            else:h[k]=v
    channels={c:np.ascontiguousarray(values[...,i],dtype='f4') for i,c in enumerate('RGB')}
    if alpha is not None:channels['A']=np.full(values.shape[:2],alpha,'f4')
    exr.File(h,channels).write(str(path))
    return dict(source_path=str(path),bytes=path.stat().st_size,sha256=sha(path),projection='cell_latlong_y_up',rotation_degrees=rotation,polar_bins=bins)

def map_values():
    q=np.zeros((7,14,3),'f4')
    q[2:5,6:8]=[5.5,1.7,2.2];q[2:5,4:6]=[1.3,3.1,7.9]
    q[0,0]=[2.,0.,41.];q[-1,-1]=[9.,8.,0.]
    q[3,9]=[30.,4.,.1];q[3,1]=[.3,37.,84.]
    return q

def solid_angle_source(values):
    h,w=values.shape[:2];edges=np.linspace(0,np.pi,h+1)
    area=(np.cos(edges[:-1])-np.cos(edges[1:]))*(2*np.pi/w)
    return np.sum(values.astype(float)*area[:,None,None],axis=(0,1))

def directions(values,r,rotation):
    """Compute by enumerating original cells and intersecting their angular
    rectangles in (azimuth, cos(latitude)), rather than indexing source
    overlap bounds for each target cell as the native implementation does."""
    h,w=values.shape[:2];cols=2*r;energy=np.zeros((r,cols,3));out=[]
    src_mu=np.cos(np.linspace(0,math.pi,h+1));tgt_mu=np.cos(np.linspace(0,math.pi,r+1))
    for sy,sx in np.argwhere(np.any(values!=0,axis=-1)):
        for y in range(r):
            mu=max(0.,min(src_mu[sy],tgt_mu[y])-max(src_mu[sy+1],tgt_mu[y+1]))
            if mu==0.:continue
            for x in range(cols):
                # Exact overlap of normalized azimuth fractions.
                frac=max(0.,min((sx+1)/w,(x+1)/cols)-max(sx/w,x/cols))
                if frac>0:energy[y,x]+=values[sy,sx].astype(float)*(2*np.pi*frac*mu)
    assert np.allclose(energy.sum(axis=(0,1)),solid_angle_source(values),rtol=1e-12,atol=1e-12)
    for y,x in np.argwhere(np.any(energy!=0,axis=-1)):
        mu=(tgt_mu[y]+tgt_mu[y+1])/2;rho=(1-mu*mu)**.5
        phi=2*np.pi*((x+.5)/cols-.5)-math.radians(rotation)
        out.append((np.array([rho*np.sin(phi),mu,-rho*np.cos(phi)]),energy[y,x]))
    return out

# Independently positioned opaque caster entirely outside the 16x16 camera.
# It can still intercept angular light paths to the visible cutout surface.
BLOCKER_Z=1.375
BLOCKER_BOUNDS=np.array([.97,1.45,-.65,.55],dtype='f4').astype(float)

def solid(o,d,rects,skip_cutout):
    camera_cutout=cutout_solid(o,d,rects,skip_cutout)
    z,inside,_=rect(o,d,BLOCKER_Z,BLOCKER_BOUNDS)
    return np.minimum(camera_cutout,np.where(inside&(z>=0),z,np.inf))

def oracle(frame,plate,tex,probe,mode=''):
    # Full independent 3D rectangle intersection, finite emitter geometry,
    # shot exposure and all radio-optical paths from actual authored positions.
    H,W=plate.shape[:2];origin=np.array([-.177+.49*(frame-100)/4,0.,0.])
    y,x,sy,sx=np.indices((H,W,2,2))
    d=np.stack([(x+(sx+.5)/2-W/2)/H,(y+(sy+.5)/2-H/2)/H,np.ones_like(x)],-1)
    o=np.broadcast_to(origin,d.shape);view=unit(-d);nv=-view[...,2,None]
    out=np.zeros((H,W,3));untouched=np.ones((H,W,3),bool)
    stats=dict(foreground=0,fg_env=0,fg_env_blocked=0,rec_env=0,rec_env_blocked=0)
    for tap in [-.375,-.125,.125,.375]:
        f=(frame+tap-100)/4;rects=geometry(f);rad=np.array([1.5,2.,.8])+f*np.array([1.3,-.6,.9])
        z=solid(o,d,rects,False);fg=z<4.;stats['foreground']+=int(fg.sum())
        z=np.minimum(z,4.);p=o+z[...,None]*d
        ct,_=transmission(o,d,z,rects,tex,'')
        color=np.array(COLORS[2]);metal=METALS[2];rough=ROUGHS[2]
        rgb=np.broadcast_to(AMBIENT*color*(1-metal)/math.pi,d.shape).copy()
        full=np.broadcast_to(AMBIENT,d.shape).copy();vis=full.copy()
        for index,pos in enumerate([None,POINT,*AREA_CELLS,*range(len(probe))]):
            env=index>=6
            if index==0:
                l=np.broadcast_to(DIRECTION,d.shape);e=np.broadcast_to(rad,d.shape);lim=4e9
            elif env:
                l=np.broadcast_to(probe[pos][0],d.shape);e=np.broadcast_to(probe[pos][1],d.shape);lim=4e9
            else:
                dv=pos-p;lim=np.linalg.norm(dv,axis=-1);l=dv/lim[...,None]
                e=(INTENSITY if index==1 else AREA_RAD*AREA_HALF.prod()*(-l[...,2,None]))/lim[...,None]**2
            # A back-facing discrete sample contributes no CG or receiver
            # light. Avoid evaluating an undefined antipodal half vector.
            if env and l[0,0,0,0,2]>=0:continue
            distance=solid(p,l,rects,fg);blocked=distance<=lim
            st,_=transmission(p,l,np.minimum(distance,lim),rects,tex,'')
            if env and mode=='no-dome-vis':st=np.ones_like(st);blocked=np.zeros_like(blocked)
            if env:
                stats['fg_env']+=int(fg.sum());stats['rec_env']+=int((~fg).sum())
                stats['fg_env_blocked']+=int((fg&blocked).sum());stats['rec_env_blocked']+=int((~fg&blocked).sum())
            st=np.where(blocked[...,None],0.,st)
            nl=np.maximum(-l[...,2,None],0.);h=unit(l+view);nh=-h[...,2,None];vh=(view*h).sum(-1,keepdims=True);a2=rough**4
            fr=.04*(1-metal)+color*metal;fr=fr+(1-fr)*(1-vh)**5
            nd=a2/(math.pi*(1+nh**2*(a2-1))**2)
            gv=.5/(nl*np.sqrt(nv*nv*(1-a2)+a2)+nv*np.sqrt(nl*nl*(1-a2)+a2))
            br=(1-metal)*(1-fr)*color/math.pi+fr*nd*gv
            rgb+=br*e*st*nl
            c=np.ones_like(nl) if env and mode=='missing-cosine' else nl
            full+=e*c;vis+=e*c*st
        ratio=vis/full
        untouched&=np.all((~fg[...,None])&(ratio==1.)&(ct==1.),axis=(2,3))
        ans=np.where(fg[...,None],rgb,plate[:,:,None,None,:3]*ratio)*ct
        out+=ans.sum(axis=(2,3))
    result=plate.copy();result[...,:3]=np.where(untouched,plate[...,:3],out/16)
    return result,stats

def dense_continuous_patch(rot,n=768):
    radiance=np.array([65.,24.,8.]);color=np.array([.6,.3,.1]);metal=.5;rough=.7
    a,b,c,d=7*math.pi/16,9*math.pi/16,math.pi/8,5*math.pi/16
    t=a+(b-a)*(np.arange(n)+.5)/n;p=c+(d-c)*(np.arange(n)+.5)/n-math.radians(rot)
    s=np.sin(t)[:,None];nl=s*np.cos(p)[None,:];nh=np.sqrt((nl+1.)/2);a2=rough**4
    ggx=a2/(math.pi*(1+nh*nh*(a2-1))**2);vis=.5/(nl+np.sqrt(nl*nl*(1-a2)+a2))
    ans=[]
    for al,li in zip(color,radiance):
        f0=.04*(1-metal)+metal*al;f=f0+(1-f0)*(1-nh)**5
        br=(1-metal)*(1-f)*al/math.pi+f*ggx*vis
        ans.append(float(li*np.mean(br*nl*s)*(b-a)*(d-c)))
    return np.array(ans)

def run(exe,out):
    out.mkdir(exist_ok=False,parents=True);maps,tex=maps_at(out)
    values=map_values();probe=probe_file(out/'reviewed-npot-dome.exr',values,8,23.5)
    plates=[plate_pixels(FIRST+i) for i in range(3)]
    for p in plates:p[0,-1,1]=-0.
    source=out/'reviewed-plates';m,dg=write_sequence(source,plates)
    a=gel_shot(source,dg,out/'native-dome',maps);a['reviewed_environment']=probe
    a['scene']['sources'].append(uv_quad(BLOCKER_BOUNDS.tolist()));a['scene']['materials'].append(mat())
    a['scene']['nodes'].append(dict(source=4,material=3,world=matrix(0,0,BLOCKER_Z)))
    beams=directions(values,8,23.5);analytical_integral=solid_angle_source(values)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,frames=[],refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);images,replay=verify_package(k,r,out/'native-dome',plates,m)
        assert replay['timeline_exact_bit_words']==3072
        report['timeline']=replay;s=r['environment_stats']
        assert s['source_size']==[14,7] and s['active_directions']==len(beams)
        np.testing.assert_allclose(s['spherical_radiance_integral_rgb'],analytical_integral,rtol=2e-14,atol=1e-12)
        prov=json.loads((out/'native-dome'/'provenance.json').read_text())
        assert prov['reviewed_environment']==probe and prov['environment_stats']==s
        for i,image in enumerate(images):
            frame=FIRST+i;want,metric=oracle(frame,plates[i],tex,beams)
            np.testing.assert_allclose(image,want,rtol=0.,atol=1.5e-6)
            counts=r['frame_stats'][i]['stats']['reviewed_probe']
            assert counts==dict(foreground_shadow_rays=metric['fg_env'],foreground_blocked_rays=metric['fg_env_blocked'],
                receiver_shadow_rays=metric['rec_env'],receiver_blocked_rays=metric['rec_env_blocked']),(counts,metric)
            controls={q:float(np.max(abs(image.astype(float)-oracle(frame,plates[i],tex,beams,q)[0]))) for q in ['missing-cosine','no-dome-vis']}
            report['frames'].append(dict(frame=frame,max_abs=float(np.max(abs(image.astype(float)-want))),
                exact_words=int((image.view('u4')==want.view('u4')).sum()),independent_counts=metric,native_stats=counts,wrong_controls=controls))
        assert all(max(f['wrong_controls'][q] for f in report['frames'])>.01 for q in controls)
        assert sum(f['native_stats']['foreground_blocked_rays'] for f in report['frames'])>0
        assert sum(f['native_stats']['receiver_blocked_rays'] for f in report['frames'])>0
        report['spherical_integral']=list(analytical_integral);report['environment_stats']=s

        # Exact black probe has no effect on prior signed-zero, optical and
        # cutout workflows, nor on the original stock sky.
        black=copy.deepcopy(a);black['reviewed_environment']=probe_file(out/'black.exr',np.zeros_like(values),8,23.5);black['output_dir']=str(out/'black-probe')
        br=k.call(C,**black);legacy=copy.deepcopy(a);legacy.pop('reviewed_environment');legacy['output_dir']=str(out/'legacy')
        lr=k.call(C,**legacy)
        assert 'reviewed_probe' not in lr['frame_stats'][0]['stats'] and br['environment_stats']['active_directions']==0
        for f in range(FIRST,FIRST+3):
            np.testing.assert_array_equal(read(out/'black-probe'/fname(f)).view('u4'),read(out/'legacy'/fname(f)).view('u4'))
        report['black_probe_legacy_exact_words']=3072

        # Dense continuous reference and actual probe rotation, on an
        # isolated one-pixel plane with independently known material.
        p=np.ones((1,1,4),'f4');src=out/'dense-source';_,dg=write_sequence(src,[p])
        b=request(src,dg,out/'dense');b['animation']={};b['scene']['lights']=[]
        b['scene']['sources']=[uv_quad((-1,1,-1,1))];b['scene']['nodes']=[dict(source=0,material=0,world=matrix(0,0,2.))]
        b['scene']['materials']=[dict(mat(),albedo=[.6,.3,.1],metallic=.5,roughness=.7)]
        b['options']['ambient_irradiance']=[0.]*3;b['options']['pixel_grid']=1;b['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
        high=np.zeros((16,32,3),'f4');high[7:9,18:21]=[65.,24.,8.]
        b['reviewed_environment']=probe_file(out/'dense-dome.exr',high,128,11.)
        k.call(C,**b);q=read(out/'dense'/fname(FIRST))[0,0,:3]
        truth=dense_continuous_patch(11.);err=float(np.max(abs(q/truth-1.)))
        assert err<.0015,(q,truth,err)
        b['reviewed_environment']['rotation_degrees']=191.;b['output_dir']=str(out/'rotated-back')
        k.call(C,**b);assert np.array_equal(read(out/'rotated-back'/fname(FIRST))[0,0,:3],[0.,0.,0.])
        report['continuous_max_relative_error']=err

        # Receiver-only empty geometry: no inferred shadow or sky, even
        # under a brilliant nonzero probe. Preserve negative and HDR words.
        no=copy.deepcopy(a);no['scene']['nodes']=[];no['scene']['lights']=[];no['animation']={}
        no.pop('reviewed_textures');no.pop('thin_absorbers');no.pop('cutout_materials');no['output_dir']=str(out/'receiver-only')
        k.call(C,**no)
        for i,f in enumerate(range(FIRST,FIRST+3)):np.testing.assert_array_equal(read(out/'receiver-only'/fname(f)).view('u4'),plates[i].view('u4'))
        report['original_receiver_only_exact_words']=3072
        def fail(name,q,needle):
            target=out/f'refused-{name}';q=dict(q,output_dir=str(target))
            try:k.call(C,**q)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not target.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        for name,tags,needle in [('missing-chroma',{'chromaticities':None},'explicit matching'),('missing-white',{'whiteLuminance':None},'explicit matching'),
          ('missing-color',{'colorInteropID':None},'explicit matching'),('wrong-white',{'whiteLuminance':203.},'white/neutral'),
          ('display-tag',{'colorInteropID':'srgb_display'},'colorInteropID')]:
            q=copy.deepcopy(a);q['reviewed_environment']=probe_file(out/(name+'.exr'),values,tags=tags);fail(name,q,needle)
        q=copy.deepcopy(a);q['reviewed_environment']=probe_file(out/'alpha.exr',values,alpha=1.);fail('alpha',q,'exactly RGB')
        bad=values.copy();bad[0,0,0]=-1.;q=copy.deepcopy(a);q['reviewed_environment']=probe_file(out/'negative.exr',bad);fail('negative',q,'nonnegative')
        q=copy.deepcopy(a);q['reviewed_environment']=probe_file(out/'not-latlong.exr',values[:,:13]);fail('wrong-shape',q,'2:1')
        q=copy.deepcopy(a);q['reviewed_environment']['bytes']+=1;fail('wrong-bytes',q,'reviewed extent')
        q=copy.deepcopy(a);q['reviewed_environment']['sha256']='0'*64;fail('stale-dome',q,'SHA256')
        # Probe, cutout and gel work all charged before touching the bad SHA.
        q=copy.deepcopy(a);q['reviewed_environment']['polar_bins']=128;q['reviewed_environment']['sha256']='0'*64
        fail('predecode-budget',q,'limit_exceeded')
        q=copy.deepcopy(a);q['reviewed_environment']['projection']='latlong';fail('ambiguous-projection',q,'expected `cell_latlong_y_up`')
        q=copy.deepcopy(a);q['reviewed_environment']['rotation_degrees']=361.;fail('bad-rotation',q,'rotation')
        path=Path(probe['source_path']);original=path.read_bytes();st=path.stat()
        dec=probe_file(out/'decoy.exr',np.flip(values,axis=1).copy(),8,23.5);replacement=Path(dec['source_path']).read_bytes()
        assert len(original)==len(replacement)
        path.write_bytes(replacement);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:fail('same-stat-decoy',a,'SHA256')
        finally:path.write_bytes(original);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert sha(path)==probe['sha256']
        report['orig_source_sha256']=probe['sha256']
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""Independent analytic dihedral-gradient, XPBD, area-mass/wind and actual
registered shutter geometry verification. No native simulation code enters
the independent numerical solution."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_sequence_reference import Kimo,KimoError,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_lens_reference import calibration,apply
from scene_registered_cutout_reference import matrix
from scene_registered_displacement_reference import coverage,frames_for,stream

C='render_scene3d_registered_cloth_sequence';CACHE='simulate_scene3d_cloth_cache';ORDINARY='render_scene3d_registered_composite_sequence'
FIRST=101;RATE=(24000,1001)


def grid(nx=4,ny=3,bounds=(-.875,.875,-.5,.5)):
    x0,x1,y0,y1=bounds;y,x=np.mgrid[:ny+1,:nx+1]
    uv=np.stack([x/nx,y/ny],-1).reshape(-1,2)
    p=np.column_stack([x0+(x1-x0)*uv[:,0],y0+(y1-y0)*uv[:,1],np.zeros(len(uv))]).astype('f4')
    fs=[]
    for j in range(ny):
        for i in range(nx):
            a=j*(nx+1)+i;b=a+1;c=a+nx+2;d=a+nx+1
            fs.extend([[a,c,b],[a,d,c]])
    return p,uv.astype('f4'),np.array(fs,'u4')


def source(nx=4,ny=3,bounds=(-.875,.875,-.5,.5)):
    p,uv,fs=grid(nx,ny,bounds);return stream(p,uv,fs)


def config(geo,nx=4,start=100,steps=8,moving=True,with_plane=True,wind=True):
    v=geo['stream']['vertices'];pins=[]
    if moving:
        for i in range(nx+1):
            p=np.array(v[i]['position'],float)
            keys=[dict(tick=0,position=p.tolist()),dict(tick=16,position=(p+[.04,0.,0.]).tolist()),dict(tick=32,position=(p+[-.035,.02,0.]).tolist())]
            pins.append(dict(vertex=i,keys=keys))
    return dict(source=0,start_frame=start,steps_per_frame=steps,iterations=6,surface_density=.7,
        stretch_compliance=.00008,bend_compliance=.004,gravity=[0.,9.8,0.],initial_velocity=[0.,0.,0.],
        velocity_damping_per_second=.8,wind_velocity=[.35,.2,7.] if wind else [0.,0.,0.],
        air_density=1.2 if wind else 0.,drag_coefficient=1.,pins=pins,
        plane=dict(axis=2,positive=False,offset=-.1875,thickness=0.) if with_plane else None)


def mesh_arrays(geo):
    s=geo['stream'];p=np.array([v['position'] for v in s['vertices']],'f4').astype(float)
    uv=np.array([v['uv'] for v in s['vertices']],'f4');fs=np.array(s['indices'],int)
    return p,uv,fs


def hinge_theta_grad(p):
    """Independent four-vertex signed dihedral gradient expressed directly
    in geometric edge lengths and face cross vectors. Native implementation
    instead uses a 12-variable dual differentiation of atan2."""
    a,b,c,d=p;e=b-a;L=np.linalg.norm(e);n0=np.cross(e,c-a);n1=np.cross(d-a,e)
    theta=np.arctan2((e/L)@np.cross(n0,n1),n0@n1)
    g2=-L*n0/(n0@n0);g3=-L*n1/(n1@n1)
    g0=-((b-c)@e)*g2/L**2-((b-d)@e)*g3/L**2
    g1=-((c-a)@e)*g2/L**2-((d-a)@e)*g3/L**2
    return theta,np.array([g0,g1,g2,g3])


def topology(p,fs):
    m={}
    for f in fs:
        for i in range(3):
            a,b,c=map(int,[f[i],f[(i+1)%3],f[(i+2)%3]])
            m.setdefault(tuple(sorted([a,b])),[]).append((a<b,c))
    edges=[];hinges=[]
    for ab,adj in sorted(m.items()):
        rest=float(np.linalg.norm(p[ab[0]]-p[ab[1]]));edges.append((np.array(ab),rest))
        if len(adj)==2:
            c,d=(adj[0][1],adj[1][1]) if adj[0][0] else (adj[1][1],adj[0][1])
            v=np.array([*ab,c,d]);theta,_=hinge_theta_grad(p[v]);hinges.append((v,theta))
    return edges,hinges


def pin_at(keys,tick):
    # Piecewise-linear exact integer tick knots, final sample held.
    if tick>=keys[-1]['tick']:return np.array(keys[-1]['position'],float)
    for a,b in zip(keys,keys[1:]):
        if a['tick']<=tick<b['tick']:
            u=(tick-a['tick'])/(b['tick']-a['tick'])
            return np.array(a['position'])+(np.array(b['position'])-a['position'])*u
    raise AssertionError(tick)


def xpbd(p,w,ids,grad,c,alpha,lam):
    den=float(np.sum(w[ids,None]*grad*grad)+alpha)
    if den==0:
        assert abs(c)<1e-9
        return lam
    dl=(-c-alpha*lam)/den
    p[ids]+=w[ids,None]*dl*grad
    return lam+dl


def solve(geo,cfg,rate,ticks):
    p,uv,fs=mesh_arrays(geo);initial=p.copy();edges,hinges=topology(p,fs)
    rawn=np.cross(p[fs[:,1]]-p[fs[:,0]],p[fs[:,2]]-p[fs[:,0]])
    areas=.5*np.linalg.norm(rawn,axis=-1);mass=np.zeros(len(p))
    np.add.at(mass,fs.reshape(-1),np.repeat(areas*cfg['surface_density']/3,3))
    inverse=1/mass;v=np.broadcast_to(cfg['initial_velocity'],p.shape).copy().astype(float)
    pins={q['vertex']:q['keys'] for q in cfg['pins']}
    for i in pins:inverse[i]=0.;v[i]=0.
    sample={};contacts=0
    dt=rate[1]/(rate[0]*cfg['steps_per_frame']);alpha_s=cfg['stretch_compliance']/dt**2;alpha_b=cfg['bend_compliance']/dt**2
    g=np.array(cfg['gravity']);wind=np.array(cfg['wind_velocity']);decay=np.exp(-cfg['velocity_damping_per_second']*dt)
    plane=cfg['plane'];axis=None if plane is None else plane['axis'];sign=None if plane is None else (1. if plane['positive'] else -1.);lim=None if plane is None else plane['offset']+plane['thickness']
    max_stretch=max_bend=0.;min_gap=None
    want=set(ticks)
    for tick in range(max(ticks)+1):
        if tick:
            # Actual oriented triangle pressure from current deformed area,
            # with independent vectorized area masses and exact face scatter.
            q=np.cross(p[fs[:,1]]-p[fs[:,0]],p[fs[:,2]]-p[fs[:,0]])
            area=.5*np.linalg.norm(q,axis=-1);n=q/(2*area[:,None])
            vn=np.sum(n*(wind-v[fs].mean(axis=1)),axis=-1)
            force=.5*cfg['air_density']*cfg['drag_coefficient']*area*vn*abs(vn)/3
            all_force=np.zeros_like(p);np.add.at(all_force,fs.reshape(-1),np.repeat(force[:,None]*n,3,axis=0))
            old=p.copy();free=inverse>0
            v[free]=(v[free]+dt*(g+all_force[free]*inverse[free,None]))*decay
            p[free]+=dt*v[free]
            for i,keys in pins.items():p[i]=pin_at(keys,tick)
            stretch_l=np.zeros(len(edges));bend_l=np.zeros(len(hinges))
            for iteration in range(cfg['iterations']):
                for j,(ids,rest) in enumerate(edges):
                    delta=p[ids[0]]-p[ids[1]];L=np.linalg.norm(delta);n=delta/L
                    stretch_l[j]=xpbd(p,inverse,ids,np.array([n,-n]),L-rest,alpha_s,stretch_l[j])
                for j,(ids,rest) in enumerate(hinges):
                    theta,grad=hinge_theta_grad(p[ids]);c=(theta-rest+math.pi)%(2*math.pi)-math.pi
                    bend_l[j]=xpbd(p,inverse,ids,grad,c,alpha_b,bend_l[j])
                if plane is not None:
                    mask=free&(sign*p[:,axis]<lim);contacts+=int(mask.sum())
                    p[mask,axis]=sign*lim
            v=(p-old)/dt
            if plane is not None:
                inside=free&(sign*p[:,axis]==lim)&(sign*v[:,axis]<0.)
                v[inside,axis]=0.
        le=max(abs(np.linalg.norm(p[ids[0]]-p[ids[1]])/L-1) for ids,L in edges)
        be=max([abs((hinge_theta_grad(p[ids])[0]-theta+math.pi)%(2*math.pi)-math.pi) for ids,theta in hinges]+[0.])
        max_stretch=max(max_stretch,le);max_bend=max(max_bend,be)
        gap=None if plane is None else float(np.min(sign*p[:,axis]-lim))
        if gap is not None:
            assert gap>=0;min_gap=gap if min_gap is None else min(min_gap,gap)
        if tick in want:
            sample[tick]=dict(positions=p.copy(),velocities=v.copy(),edge_error=le,hinge_error=be,plane_gap=gap)
    return sample,dict(mass=float(mass.sum()),area=float(areas.sum()),edges=len(edges),hinges=len(hinges),max_stretch=max_stretch,max_bend=max_bend,min_gap=min_gap,plane_projections=contacts)


def scene_for(geo,world=None):
    return dict(sources=[geo],nodes=[dict(source=0,material=0,world=world or matrix(.12,-.1,3.6))],
        materials=[dict(mat(),albedo=[.12,.48,.58],metallic=.23,roughness=.46,double_sided=True)],
        lights=[dict(kind='directional',travel_direction=[.63,.26,1.],radiance=[2.5,2.1,1.5])],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))


def authored(src,digest,out,w,h,scene,cfg,rate=RATE,samples=2,grid=2,calibrated=True):
    a=dict(scene=scene,animation={},cloth=cfg,options=dict(receiver=dict(center=[0.,0.,6.5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[6.,4.]),
         ambient_irradiance=[.32,.38,.51],pixel_grid=grid),
        registration='per_frame_frozen_pinhole',shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=samples) if samples>1 else dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    return apply(a,calibration(w,h)) if calibrated else a


def ticks_for(a,frame):
    c=a['cloth'];s=a['shutter'];n=s['samples'];den=2*n*s['denominator']
    values=[]
    for j in range(n):
        off=0 if n==1 else 2*n*s['open_offset']+(2*j+1)*(s['close_offset']-s['open_offset'])
        num=((frame-c['start_frame'])*den+off)*c['steps_per_frame'];assert num>=0 and num%den==0
        values.append(num//den)
    return values


def native_cache(k,scene,cfg,rate,ticks):
    return k.call(CACHE,scene=scene,cloth=cfg,rate=dict(num=rate[0],den=rate[1]),sample_ticks=ticks)


def expected_stream(geo,positions):
    p,uv,fs=mesh_arrays(geo);p=positions.astype('f4')
    n,t=frames_for(p,uv,fs)
    return stream(p,uv,fs,n,t)


def compare_cache(k,scene,cfg,rate,ticks,independent):
    native=native_cache(k,scene,cfg,rate,ticks);samples=native['samples'];st=native['simulation']
    assert [q['tick'] for q in samples]==list(ticks)
    truth,stats=independent
    assert st['unique_stretch_edges']==stats['edges'] and st['rest_dihedral_hinges']==stats['hinges']
    assert abs(st['rest_area']-stats['area'])<1e-10 and abs(st['total_rest_mass']-stats['mass'])<1e-10
    assert st['max_pin_error']==0. and st['work']['actual_solver_steps']==max(ticks)
    assert st['work']['plane_projections']==stats['plane_projections']
    max_p=max_v=max_n=max_t=0.;exact_positions=total_positions=0;receipts=[]
    for q in samples:
        t=q['tick'];p=np.array(q['positions']);v=np.array(q['velocities']);r=truth[t]
        max_p=max(max_p,float(np.max(abs(p-r['positions']))));max_v=max(max_v,float(np.max(abs(v-r['velocities']))))
        expect=expected_stream(scene['sources'][0],r['positions'])['stream']
        actual=q['stream'];assert actual['indices']==expect['indices']
        pp=np.array([v['position'] for v in actual['vertices']],'f4');ee=np.array([v['position'] for v in expect['vertices']],'f4')
        nn=np.array([v['normal'] for v in actual['vertices']],'f4');en=np.array([v['normal'] for v in expect['vertices']],'f4')
        tt=np.array([v['tangent'] for v in actual['vertices']],'f4');et=np.array([v['tangent'] for v in expect['vertices']],'f4')
        max_n=max(max_n,float(np.max(abs(nn.astype(float)-en))));max_t=max(max_t,float(np.max(abs(tt.astype(float)-et))))
        exact_positions+=int((pp.view('u4')==ee.view('u4')).sum());total_positions+=pp.size
        assert np.array_equal(tt[:,3],et[:,3])
        if cfg['plane']:
            pl=cfg['plane'];sign=1 if pl['positive'] else -1
            assert np.all(sign*pp[:,pl['axis']].astype(float)>=pl['offset']+pl['thickness'])
            assert q['receipt']['min_native_plane_gap']>=0.
        receipts.append(q['receipt'])
    assert max_p<2e-9 and max_v<2e-7 and max_n<2e-6 and max_t<2e-6,(max_p,max_v,max_n,max_t)
    return native,dict(max_f64_position_error=max_p,max_f64_velocity_error=max_v,max_native_normal_error=max_n,max_native_tangent_error=max_t,
        exact_native_position_words=exact_positions,total_native_position_words=total_positions,independent=stats,native_work=st['work'],samples=receipts)


def plate_values(f,w,h):
    y,x=np.mgrid[:h,:w]
    p=np.stack([.24+.009*x+.025*(f-FIRST),.19+.012*y,.25+.02*((x+2*y)%7),np.ones_like(x)],-1).astype('f4')
    p[0,0,2]=-0.
    return p


def compare_shot(k,a,plates,manifest,out,rate,truth,native_cache_result=None):
    result=k.call(C,**a);dst=Path(a['output_dir'])
    pics,replay=verify_package(k,result,dst,plates,manifest,first=manifest['first_frame'],rate=rate)
    h,w=plates[0].shape[:2];ref_dir=out/'independent-explicit-tap-renders';ref_dir.mkdir(exist_ok=False)
    metrics=[]
    for i,(p,photo) in enumerate(zip(pics,plates)):
        frame=manifest['first_frame']+i;ts=ticks_for(a,frame)
        masks=[];refs=[];fg=blocked=0
        for j,t in enumerate(ts):
            geo=expected_stream(a['scene']['sources'][0],truth[t]['positions'])
            q=copy.deepcopy(a);q.pop('cloth');q['scene']['sources'][0]=geo
            q['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
            # Each explicit independent tap renders the whole tiny source
            # sequence; only this known frame participates in the exposure.
            q['output_dir']=str(ref_dir/f'f{frame}-t{j}')
            k.call(ORDINARY,**q);im=read(Path(q['output_dir'])/fname(frame),frame,rate);refs.append(im)
            # Independent actual mesh triangle intersections, not image masks.
            cov=coverage(q,geo,w,h);masks.append(cov['mask']);fg+=int(cov['fg'].sum());blocked+=int(cov['blocks'].sum())
        expected=(np.mean(np.array(refs).astype(float),axis=0)).astype('f4')
        np.testing.assert_allclose(p,expected,atol=2e-6,rtol=0)
        mask=np.any(masks,axis=0)
        np.testing.assert_array_equal(p[~mask].view('u4'),photo[~mask].view('u4'))
        st=result['frame_stats'][i]['stats'];assert st['foreground_subsamples']==fg and st['receiver_blocked_rays']==blocked,(st,fg,blocked)
        metrics.append(dict(frame=frame,ticks=ts,max_abs_explicit_stream_error=float(np.max(abs(p.astype(float)-expected))),
            exact_rgb_words=int((p.view('u4')==expected.view('u4')).sum()),total_words=p.size,exact_outside_pixels=int((~mask).sum()),
            independent_foreground_subsamples=fg,independent_blocked_receiver_rays=blocked,native=st))
    receipt=result['cloth_stats'];assert receipt['actual_tap_stream_uses']==sum(len(m['ticks']) for m in metrics)
    assert [t['tick'] for t in receipt['tap_plan']]==[t for m in metrics for t in m['ticks']]
    if native_cache_result:
        hashes={q['tick']:q['receipt']['stream_sha256'] for q in native_cache_result['samples']}
        for q in receipt['simulation']['samples']:assert hashes[q['tick']]==q['stream_sha256']
    return pics,metrics,replay,receipt


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True);report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    geo=source();scene=scene_for(geo);cfg=config(geo)
    ticks=list(range(37));ind=solve(geo,cfg,RATE,ticks);assert ind[1]['plane_projections']>0
    # Independently closed-form hinge gradient vs central differences.
    p=np.array([[.1,-.12,.03],[1.,.2,.1],[.17,.93,.25],[.33,-.71,.45]])
    theta,g=hinge_theta_grad(p);fd=np.zeros((4,3))
    for i in range(4):
        for j in range(3):
            e=np.zeros_like(p);e[i,j]=1e-6
            fd[i,j]=(hinge_theta_grad(p+e)[0]-hinge_theta_grad(p-e)[0])/(2e-6)
    report['independent_hinge_gradient_max_fd_error']=float(np.max(abs(g-fd)));assert report['independent_hinge_gradient_max_fd_error']<1e-8
    with Kimo(exe=str(exe),timeout=300.) as k:
        cache,metrics=compare_cache(k,scene,cfg,RATE,ticks,ind);report['all_ticks']=metrics
        repeated=native_cache(k,scene,cfg,RATE,ticks)
        assert repeated['samples']==cache['samples'];report['deterministic_full_cache_exact']=True
        # Uniform-force semi-implicit discrete freefall and step refinement:
        # independently known exact position at n steps. All cloth edge and
        # hinge constraints have zero deformation under translation.
        conv=[]
        for steps in (4,8,16):
            free=config(geo,start=100,steps=steps,moving=False,with_plane=False,wind=False);free['velocity_damping_per_second']=0.;free['gravity']=[0.,9.8,0.]
            t=steps*2;z=native_cache(k,scene,free,RATE,[t])
            pos=np.array(z['samples'][0]['positions']);p0,_,_=mesh_arrays(geo);dt=RATE[1]/(RATE[0]*steps);n=t
            expected=np.array([0.,9.8*dt*dt*n*(n+1)/2,0.])
            err=float(np.max(abs(pos-p0-expected)));assert err<1e-10
            continuous=.5*9.8*(n*dt)**2;conv.append(dict(steps_per_frame=steps,discrete_max_abs_error=err,continuous_error=abs((pos-p0)[0,1]-continuous)))
        assert conv[2]['continuous_error']<conv[1]['continuous_error']<conv[0]['continuous_error'];report['freefall']=conv
        # Actual registered calibrated fractional NTSC two-tap shot.
        w,h=40,24;plates=[plate_values(f,w,h) for f in range(FIRST,FIRST+3)];src=out/'reviewed-photo';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
        a=authored(src,digest,out/'native-cloth',w,h,scene,cfg)
        _,records,replay,receipt=compare_shot(k,a,plates,manifest,out,RATE,ind[0],cache)
        assert all(r['independent_foreground_subsamples']>0 and r['independent_blocked_receiver_rays']>0 for r in records)
        assert len({q['stream_sha256'] for q in receipt['simulation']['samples']})>1
        report.update(registered_frames=records,timeline=replay,registered_simulation=receipt)
        # A single center sample eliminates intentional F32-per-tap reference
        # rounding; same actual independent cloth mesh at the exact tick.
        b=copy.deepcopy(a);b['output_dir']=str(out/'native-center-cloth');b['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
        q=out/'center-reference';q.mkdir()
        _,recs,rep,_=compare_shot(k,b,plates,manifest,q,RATE,ind[0],cache)
        report['center_frames']=recs;report['center_timeline']=rep
        # Typed transactional refusals.
        bad={}
        def reject(name,edit):
            q=copy.deepcopy(a);q['output_dir']=str(out/('refuse-'+name));edit(q)
            try:k.call(C,**q)
            except KimoError as e:assert not Path(q['output_dir']).exists();bad[name]=str(e).splitlines()[0]
            else:raise AssertionError(name+' accepted')
        reject('unaligned-shutter',lambda q:q['cloth'].update(steps_per_frame=7))
        reject('before-sim-start',lambda q:q['cloth'].update(start_frame=FIRST))
        reject('negative-density',lambda q:q['cloth'].update(surface_density=-1))
        reject('ambiguous-pin',lambda q:q['cloth']['pins'][0]['keys'][0].update(position=[0,0,0]))
        reject('nonrepresentable-plane',lambda q:q['cloth']['plane'].update(offset=-.12345))
        reject('rest-plane-penetration',lambda q:q['cloth']['plane'].update(offset=.125))
        reject('cloth-placement-animation',lambda q:q['animation'].update(nodes=[dict(node=0,translation=dict(times=[0.],values=[[0,0,3]]))]))
        reject('unsupported-self-collision',lambda q:q['cloth'].update(self_collision=True))
        reject('nonrigid-placement',lambda q:q['scene']['nodes'][0]['world'][0].__setitem__(0,2.))
        def seam(q):
            s=q['scene']['sources'][0]['stream'];s['vertices'].append(copy.deepcopy(s['vertices'][0]));s['indices'][0][0]=len(s['vertices'])-1
        reject('ambiguous-seam',seam)
        reject('tick-budget',lambda q:q['cloth'].update(start_frame=0,steps_per_frame=64))
        before=(out/'native-cloth'/'manifest.json').read_bytes()
        try:k.call(C,**a)
        except KimoError:pass
        else:raise AssertionError('previous destination overwritten')
        assert before==(out/'native-cloth'/'manifest.json').read_bytes()
        report['refusals']=bad
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

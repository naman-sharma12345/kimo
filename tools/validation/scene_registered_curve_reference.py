#!/usr/bin/env python3
"""Independent Bernstein/quaternion finite swept tubes and actual native
registered scene verification. The native source uses Hermite and Rodrigues.
Opaque polygonal curve surfaces, not a screen line or full hair shader."""
import argparse,copy,hashlib,json,math,struct
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_sequence_reference import Kimo,KimoError,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_lens_reference import calibration,apply
from scene_registered_cutout_reference import matrix
from scene_registered_displacement_reference import camera_rays,bounded_raycast,stream,unit

C='render_scene3d_registered_curve_sequence';G='generate_scene3d_curve_sweeps';ORDINARY='render_scene3d_registered_composite_sequence'
RATE=(24000,1001);FIRST=101


def knot(p,t,r,d):
    return dict(position=list(p),tangent=list(t),radius=r,radius_tangent=d)


def straight(sides=16):
    return dict(strands=[dict(knots=[knot([0,0,0],[0,0,2],.25,-.125),knot([0,0,2],[0,0,2],.125,-.125)],
        seam_reference=[1.,0.,0.],axial_steps_per_segment=4,radial_sides=sides)])


def curved():
    return dict(strands=[dict(knots=[
        knot([-.95,-.20,0.],[.96,.62,.12],.115,-.035),
        knot([.0,.22,.27],[.97,.025,.30],.080,-.04),
        knot([.94,-.13,.49],[.82,-.51,.18],.035,-.025)],
        seam_reference=[.13,0.,1.],axial_steps_per_segment=8,radial_sides=12)])


def controls(a,b):
    p=np.array([a['position'],b['position']],float);t=np.array([a['tangent'],b['tangent']],float)
    r=np.array([a['radius'],b['radius']],float);dr=np.array([a['radius_tangent'],b['radius_tangent']],float)
    return np.array([p[0],p[0]+t[0]/3,p[1]-t[1]/3,p[1]]),np.array([r[0],r[0]+dr[0]/3,r[1]-dr[1]/3,r[1]])


def casteljau(c,u):
    q=np.asarray(c,float).copy()
    while len(q)>1:q=(1-u)*q[:-1]+u*q[1:]
    return q[0]


def restricted(c,a,b):
    # Independent de Casteljau subdivision: restricted control polygon,
    # not native sample-derivative midpoint reconstruction.
    def split(c,u):
        q=np.asarray(c,float).copy();l=[q[0].copy()];r=[q[-1].copy()]
        while len(q)>1:
            q=(1-u)*q[:-1]+u*q[1:];l.append(q[0].copy());r.append(q[-1].copy())
        return np.array(l),np.array(r[::-1])
    _,right=split(c,a)
    left,_=split(right,(b-a)/(1-a))
    return left


def transport_quat(a,b,x):
    q=np.r_[1.+a@b,np.cross(a,b)];q=unit(q);w=q[0];v=q[1:]
    # Independent quaternion sandwich rotation (no Rodrigues formula).
    y=(w*w-v@v)*x+2*v*(v@x)+2*w*np.cross(v,x)
    return unit(y-b*(y@b))


def ring_reference(s):
    points=[];tangents=[];radii=[];max_curv=0.;lower=np.inf;cone=1.
    n=s['axial_steps_per_segment']
    for a,b in zip(s['knots'],s['knots'][1:]):
        p,r=controls(a,b);d=3*np.diff(p,axis=0)
        for i in range(n):
            if not points:
                points.append(p[0]);tangents.append(unit(d[0]));radii.append(r[0])
            u=(i+1)/n;points.append(casteljau(p,u));tangents.append(unit(casteljau(d,u)));radii.append(casteljau(r,u))
            q=restricted(p,i/n,u);qd=3*np.diff(q,axis=0)
            axis=unit(qd[0]);proj=qd@axis;m=proj.min()
            co=(proj/np.linalg.norm(qd,axis=-1)).min();cone=min(cone,co)
            qr=restricted(r,i/n,u)
            cb=float(qr.max()*np.linalg.norm(2*np.diff(qd,axis=0),axis=-1).max()/m**2)
            lower=min(lower,m);max_curv=max(max_curv,cb)
            assert qr.min()>0 and co>=math.cos(math.pi/6)-1e-12 and cb<=.5,(co,cb)
    p=np.array(points);t=np.array(tangents);r=np.array(radii)
    ns=unit(np.array(s['seam_reference'])-t[0]*(t[0]@s['seam_reference']))
    normals=[ns];bs=[unit(np.cross(t[0],ns))]
    for i in range(1,len(p)):
        ns=transport_quat(t[i-1],t[i],ns)
        b=unit(np.cross(t[i],ns));ns=unit(np.cross(b,t[i]))
        normals.append(ns);bs.append(b)
    N=np.array(normals);B=np.array(bs)
    theta=np.arange(s['radial_sides'])*math.tau/s['radial_sides']
    rings=(p[:,None]+r[:,None,None]*(np.cos(theta)[None,:,None]*N[:,None]+np.sin(theta)[None,:,None]*B[:,None])).astype('f4')
    chord=np.r_[0.,np.cumsum(np.linalg.norm(np.diff(p,axis=0),axis=-1))]
    u=(chord/chord[-1]).astype('f4')
    return rings,p,t,r,u,dict(max_radius_curvature_bound=max_curv,min_derivative_projection=float(lower),min_derivative_cone_cos=float(cone),length=float(chord[-1]))


def face_terms(p,uv,fs):
    a,b,c=np.moveaxis(p.astype(float)[fs],1,0);e=b-a;f=c-a
    a,b,c=np.moveaxis(uv.astype(float)[fs],1,0);du=b-a;dv=c-a
    det=du[:,0]*dv[:,1]-du[:,1]*dv[:,0]
    raw=np.cross(e,f);area=np.linalg.norm(raw,axis=-1)
    assert np.min(area)>0 and np.min(abs(det))>0
    t=(e*dv[:,1:]-f*du[:,1:])/det[:,None]
    b=(f*du[:,:1]-e*dv[:,:1])/det[:,None]
    return raw,t,b,area,det


def frame(n,t,b):
    n=unit(n);t=unit(t-n*np.sum(n*t,axis=-1,keepdims=True))
    h=np.sign(np.sum(np.cross(n,t)*b,axis=-1))
    return n.astype('f4'),np.concatenate([t,h[...,None]],axis=-1).astype('f4')


def independent_strand(s):
    rings,centers,tan,radii,u,metric=ring_reference(s)
    nr,nr_side=rings.shape[:2];stride=nr_side+1
    # Exact duplicate geometry of UV seam; cap duplicates intentionally
    # split geometric/shading charts, not independently evaluated vertices.
    p=np.concatenate([rings,rings[:,:1]],axis=1).reshape(-1,3)
    uv=np.stack(np.broadcast_arrays(u[:,None],np.arange(stride,dtype='f4')[None]/np.float32(nr_side)),-1).reshape(-1,2)
    fs=[]
    for i in range(nr-1):
        for j in range(nr_side):
            a=i*stride+j;b=a+1;c=a+stride;d=c+1
            fs.extend([[a,b,c],[b,d,c]])
    fs=np.array(fs,'u4')
    raw,t,b,area,det=face_terms(p,uv,fs);assert np.all(det<0)
    canonical=np.arange(len(p)).reshape(nr,stride)
    canon=(canonical//stride*nr_side+canonical%stride%nr_side).reshape(-1)
    reduced=np.zeros((nr*nr_side,3,3),float)
    for i in range(3):
        np.add.at(reduced[:,0],canon[fs[:,i]],raw)
        np.add.at(reduced[:,1],canon[fs[:,i]],t*area[:,None])
        np.add.at(reduced[:,2],canon[fs[:,i]],b*area[:,None])
    n,t=frame(reduced[:,0],reduced[:,1],reduced[:,2]);n=n[canon];t=t[canon]
    assert np.all(t[:,3]==-1)
    assert np.min(np.sum(unit(raw)[:,None]*n[fs],axis=-1))>0
    theta=np.arange(nr_side)*math.tau/nr_side
    capuv=np.concatenate([np.stack([.5+.5*np.cos(theta),.5+.5*np.sin(theta)],axis=-1),[[.5,.5]]]).astype('f4')
    # The topological IDs below weld only known seam/rim duplicates,
    # never infer equality or weld two distinct strands.
    weld=canon.copy()
    for end in (False,True):
        base=len(p);q=rings[-1 if end else 0];cp=np.concatenate([q,centers[-1 if end else 0,None].astype('f4')])
        cf=np.array([[nr_side,j,(j+1)%nr_side] if end else [nr_side,(j+1)%nr_side,j] for j in range(nr_side)],'u4')
        raw,tt,bb,area,dt=face_terms(cp,capuv,cf)
        cn,ct=frame(raw.sum(axis=0),(tt*area[:,None]).sum(axis=0),(bb*area[:,None]).sum(axis=0))
        assert ct[3]==(1 if end else -1)
        p=np.concatenate([p,cp]);uv=np.concatenate([uv,capuv]);fs=np.concatenate([fs,cf+base])
        n=np.concatenate([n,np.tile(cn,(nr_side+1,1))]);t=np.concatenate([t,np.tile(ct,(nr_side+1,1))])
        weld=np.r_[weld,np.arange(nr_side)+(nr-1 if end else 0)*nr_side,nr*nr_side+int(end)]
    # Welded by authored index topology: every edge opposite-oriented twice,
    # Euler characteristic 2. No spatial global intersection assertion.
    e={}
    for f in weld[fs]:
        for a,b in zip(f,np.roll(f,-1)):e.setdefault(tuple(sorted([int(a),int(b)])),[]).append(int(a)<int(b))
    assert all(len(q)==2 and sum(q)==1 for q in e.values())
    assert len(np.unique(weld))-len(e)+len(fs)==2
    metric.update(rings=nr,vertices=len(p),triangles=len(fs),welded_edges=len(e),welded_euler_characteristic=2)
    return p,uv,fs,n,t,metric


def independent(source):
    arrays=[];indices=[];offset=0;metrics=[]
    for strand in source['strands']:
        p,uv,f,n,t,m=independent_strand(strand)
        arrays.append((p,uv,n,t));indices.append(f+offset);offset+=len(p);metrics.append(m)
    p,uv,n,t=map(np.concatenate,zip(*arrays));f=np.concatenate(indices)
    return stream(p,uv,f,n,t),metrics


def words(s):
    return np.array([v['position']+v['normal']+v['uv']+v['tangent'] for v in s['vertices']],'<f4')


def stream_sha(s):
    w=words(s);fs=np.asarray(s['indices'],'<u4')
    return hashlib.sha256(struct.pack('<QQ',len(w),len(fs))+w.tobytes()+fs.tobytes()).hexdigest()


def compare_stream(k,source):
    geo,metric=independent(source);ref=geo['stream'];actual=k.call(G,curve_source=source)
    st=actual['stats'];s=actual['stream'];aw=words(s);ew=words(ref)
    np.testing.assert_array_equal(s['indices'],ref['indices'])
    np.testing.assert_allclose(aw,ew,rtol=0.,atol=2e-6)
    # Independently hash the actual returned ordered stream ABI, not JSON.
    assert stream_sha(s)==st['stream_sha256']
    assert st['vertices']==len(aw) and st['triangles']==len(s['indices'])
    exact=(aw.view('u4')==ew.view('u4'))
    for r,m,spec in zip(st['strands'],metric,source['strands']):
        assert r['rings']==m['rings'] and r['vertices']==m['vertices'] and r['triangles']==m['triangles']
        assert abs(r['sampled_centerline_length']-m['length'])<1e-10
        assert abs(r['max_local_radius_curvature_bound']-m['max_radius_curvature_bound'])<1e-8
        assert abs(r['min_local_derivative_projection']-m['min_derivative_projection'])<1e-9
        sides=r['sides'];nr=r['rings'];first=r['first_vertex'];stride=sides+1
        rows=aw[first:first+nr*stride].reshape(nr,stride,12)
        np.testing.assert_array_equal(rows[:,0,:7].view('u4'),rows[:,-1,:7].view('u4'))
        np.testing.assert_array_equal(rows[:,0,8:].view('u4'),rows[:,-1,8:].view('u4'))
        np.testing.assert_array_equal(rows[:,0,6],rows[:,-1,6])
        assert np.all(rows[:,0,7]==0.) and np.all(rows[:,-1,7]==1.)
        start=first+nr*stride
        np.testing.assert_array_equal(aw[start:start+sides,:3].view('u4'),rows[0,:sides,:3].view('u4'))
        np.testing.assert_array_equal(aw[start+stride:start+stride+sides,:3].view('u4'),rows[-1,:sides,:3].view('u4'))
    return geo,actual,dict(independent=metric,native=st,exact_words=int(exact.sum()),total_words=aw.size,
        exact_position_words=int(exact[:,:3].sum()),total_position_words=len(aw)*3,
        max_position=float(abs(aw[:,:3].astype(float)-ew[:,:3]).max()),max_normal=float(abs(aw[:,3:6].astype(float)-ew[:,3:6]).max()),
        max_tangent=float(abs(aw[:,8:].astype(float)-ew[:,8:]).max()),max_uv=float(abs(aw[:,6:8].astype(float)-ew[:,6:8]).max()))



def independent_nearest(tris,origin,direction):
    # Direct linear-system intersection oracle, not the native BVH's
    # Moller or sheared edge code. Exclude singular systems and exact edges.
    a,b,c=np.moveaxis(tris,1,0)
    A=np.stack([b-a,c-a,-np.broadcast_to(direction,a.shape)],axis=-1)
    det=np.linalg.det(A);valid=abs(det)>1e-12;ids=np.flatnonzero(valid)
    q=np.linalg.solve(A[ids],(origin-a[ids])[...,None])[...,0]
    u,v,t=q.T;ok=(u>=0)&(v>=0)&(u+v<=1)&(t>=.1)&(t<=30.)
    if not np.any(ok):return None
    choice=np.argmin(np.where(ok,t,np.inf))
    return int(ids[choice]),float(t[choice]),np.array([1-u[choice]-v[choice],u[choice],v[choice]])


def native_depth(k,geo,native):
    # Public native raw BVH on the actual generated ABI positions. The
    # independent oracle uses its own Bernstein/quaternion finite surface.
    # Non-edge interior hits prove actual nearest 3D depth, not image masks.
    shift=np.array([-.22,-.14,3.35])
    expected=(words(geo['stream'])[:,:3].astype(float)+shift).astype('f4').astype(float)
    actual=(words(native['stream'])[:,:3].astype(float)+shift).astype('f4').astype(float)
    fs=np.asarray(geo['stream']['indices'])
    triangles=expected[fs];mesh=dict(positions=actual.tolist(),indices=fs.tolist())
    o=np.zeros(3);hits=[];seen=set()
    for f in np.linspace(0,len(fs)-1,90,dtype=int):
        d=unit(triangles[f].mean(axis=0))
        want=independent_nearest(triangles,o,d)
        if want is None or want[2].min()<.035 or want[0] in seen:continue
        got=k.call('raycast_mesh_raw',mesh=mesh,ray=dict(origin=o.tolist(),direction=d.tolist(),t_min=.1,t_max=30.))['hit']
        assert got is not None and got['triangle']==want[0],(got,want)
        e=abs(got['t']-want[1]);b=float(np.max(abs(np.array(got['barycentric'])-want[2])))
        assert e<1e-6 and b<3e-5,(e,b,got,want)
        hits.append(dict(triangle=want[0],expected_depth=want[1],actual_depth=got['t'],depth_abs_error=e,barycentric_max_error=b))
        seen.add(want[0])
        if len(hits)==16:break
    assert len(hits)==16
    for d in ([1.,0.,0.],[-1.,0.,0.],[0.,0.,-1.]):
        assert independent_nearest(triangles,o,np.array(d)) is None
        assert k.call('raycast_mesh_raw',mesh=mesh,ray=dict(origin=o.tolist(),direction=d,t_min=.1,t_max=30.))['hit'] is None
    return dict(actual_distinct_nearest_triangles=len(hits),misses=3,max_depth_abs_error=max(q['depth_abs_error'] for q in hits),
        max_barycentric_error=max(q['barycentric_max_error'] for q in hits),hits=hits)


def frustum(k):
    results=[]
    for sides in (8,16,32):
        _,native,proof=compare_stream(k,straight(sides));p=words(native['stream'])[:,:3].astype(float);fs=np.array(native['stream']['indices'])
        a,b,c=np.moveaxis(p[fs],1,0);vol=float(np.sum(np.einsum('ij,ij->i',a,np.cross(b,c)))/6)
        area=np.linalg.norm(np.cross(b-a,c-a),axis=-1)*.5
        scale=sides*.5*math.sin(math.tau/sides);r0,r1,z=.25,.125,2.
        goal=scale*z*(r0*r0+r0*r1+r1*r1)/3
        continuous=math.pi*z*(r0*r0+r0*r1+r1*r1)/3
        cap0=float(area[-2*sides:-sides].sum());cap1=float(area[-sides:].sum())
        assert abs(vol-goal)<1e-8 and abs(cap0-scale*r0*r0)<1e-8 and abs(cap1-scale*r1*r1)<1e-8
        results.append(dict(sides=sides,actual_volume=vol,analytic_polygon_volume=goal,continuous_volume=continuous,
            analytic_polygon_max_error=max(abs(vol-goal),abs(cap0-scale*r0*r0),abs(cap1-scale*r1*r1)),
            continuous_volume_error=abs(vol-continuous),stream=proof))
    assert results[0]['continuous_volume_error']>results[1]['continuous_volume_error']>results[2]['continuous_volume_error']
    return results


def authored(src,digest,out,w,h,first=FIRST,rate=RATE,calibrated=True,grid=2,samples=2):
    scene=dict(sources=[],nodes=[],materials=[dict(mat(),albedo=[.78,.37,.11],metallic=.58,roughness=.40),
        dict(mat(),albedo=[.09,.40,.54],metallic=.32,roughness=.50)],
        lights=[dict(kind='directional',travel_direction=[1.21,.25,1.],radiance=[2.6,2.2,1.7])],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    a=dict(scene=scene,curve_sources=[curved()],curve_nodes=[
        dict(source=0,material=0,world=matrix(-.22,-.14,3.35)),dict(source=0,material=1,world=matrix(-4.45,.25,3.30))],
        animation={},options=dict(receiver=dict(center=[0.,0.,6.5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[6.,4.]),
        ambient_irradiance=[.32,.37,.48],pixel_grid=grid),registration='per_frame_frozen_pinhole',
        shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=samples) if samples>1 else dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    if samples>1:
        times=[(first-1)*rate[1]/rate[0],(first+3)*rate[1]/rate[0]]
        a['animation']['nodes']=[dict(node=0,translation=dict(times=times,values=[[-.32,-.20,3.35],[.39,.15,3.55]]))]
    return apply(a,calibration(w,h)) if calibrated else a


def ordinary(a,geos,out):
    q=copy.deepcopy(a);base=len(q['scene']['sources']);q['scene']['sources']+=geos
    q['scene']['nodes'] += [dict(n,source=n['source']+base) for n in q.pop('curve_nodes')]
    q.pop('curve_sources');q['output_dir']=str(out)
    return q


def tap_times(a,frame,rate):
    sh=a['shutter'];n=sh['samples'];den=2*n*sh['denominator']
    return [(frame*den+(2*n*sh['open_offset']+(2*j+1)*(sh['close_offset']-sh['open_offset'])))*rate[1]/(den*rate[0]) for j in range(n)]


def triangles(a,time):
    scene=a['scene'];animation={n['node']:n for n in a['animation'].get('nodes',[])}
    meshes=[]
    for i,node in enumerate(scene['nodes']):
        m=np.array(node['world'],float);tr=animation.get(i)
        if tr is not None:
            # Controlled witness uses only ordinary translation rails.
            rail=tr['translation'];times=rail['times'];values=np.array(rail['values'])
            v=np.array([np.interp(time,times,values[:,j]) for j in range(3)])
            m=np.eye(4);m[:3,3]=v
        s=scene['sources'][node['source']]['stream'];p=np.array([v['position'] for v in s['vertices']],'f4').astype(float)
        p=(p@m[:3,:3].T+m[:3,3]).astype('f4').astype(float)
        meshes.append(p[np.asarray(s['indices'])])
    return meshes


def coverage(a,tris,w,h):
    d=camera_rays(a,w,h);shape=d.shape[:-1];d=d.reshape(-1,3)
    depth=bounded_raycast(tris,np.zeros_like(d),d,.1)
    rec=a['options']['receiver'];z=rec['center'][2];p=d*z
    visible=(abs(p[:,0]-rec['center'][0])<=rec['half_size'][0])&(abs(p[:,1]-rec['center'][1])<=rec['half_size'][1])
    fg=(depth<4e9)&(~visible|(depth<z));recv=visible&~fg
    light=unit(-np.array(a['scene']['lights'][0]['travel_direction']))
    ids=np.flatnonzero(recv);blocked=np.zeros(len(d),bool)
    blocked[ids]=bounded_raycast(tris,p[ids],np.broadcast_to(light,(len(ids),3)),1e-8)<4e9
    return dict(fg=fg,blocks=blocked,mask=np.any((fg|blocked).reshape(shape),axis=(2,3)),depth=depth)


def compare_shot(k,a,plates,manifest,out,rate,geos,stream_proofs,offcamera=False):
    result=k.call(C,**a);dest=Path(a['output_dir'])
    q=ordinary(a,geos,out/'independent-explicit-streams')
    k.call(ORDINARY,**q)
    pictures,timeline=verify_package(k,result,dest,plates,manifest,first=manifest['first_frame'],rate=rate)
    stats=result['native_curve_stats'];assert len(stats['generated_sources'])==len(geos)
    for i,s in enumerate(stats['generated_sources']):
        assert s['source']==len(a['scene']['sources'])+i
        assert s['stream_sha256']==stream_proofs[i]['native']['stream_sha256']
        assert s['instances']==sum(n['source']==i for n in a['curve_nodes'])
    provenance=json.loads((dest/'provenance.json').read_text())
    assert provenance['scene']==a['scene'] and provenance['native_curves']['curve_sources']==a['curve_sources']
    assert provenance['native_curves']['curve_nodes']==a['curve_nodes']
    h,w=plates[0].shape[:2];records=[]
    for i,(p,phot) in enumerate(zip(pictures,plates)):
        f=manifest['first_frame']+i;reference=read(Path(q['output_dir'])/fname(f),f,rate)
        np.testing.assert_allclose(p,reference,rtol=0.,atol=2e-6)
        fg=blocked=off_blocks=inserted_off_blocks=0;masks=[]
        for t in tap_times(a,f,rate):
            meshes=triangles(q,t);cov=coverage(q,np.concatenate(meshes),w,h)
            fg+=int(cov['fg'].sum());blocked+=int(cov['blocks'].sum());masks.append(cov['mask'])
            if offcamera:
                off=coverage(q,meshes[-1],w,h);assert not off['fg'].any()
                no=coverage(q,np.concatenate(meshes[:-1]),w,h)
                off_blocks+=int(off['blocks'].sum());inserted_off_blocks+=int((cov['blocks']&~no['blocks']).sum())
        mask=np.any(masks,axis=0)
        np.testing.assert_array_equal(p[~mask].view('u4'),phot[~mask].view('u4'))
        st=result['frame_stats'][i]['stats'];assert st['foreground_subsamples']==fg and st['receiver_blocked_rays']==blocked,(st,fg,blocked)
        if offcamera:assert off_blocks>0 and inserted_off_blocks>0
        records.append(dict(frame=f,max_abs_raster=float(abs(p.astype(float)-reference).max()),exact_words=int((p.view('u4')==reference.view('u4')).sum()),
            total_words=p.size,exact_outside_pixels=int((~mask).sum()),independent_foreground_samples=fg,independent_receiver_blocked=blocked,
            off_camera_independent_shadow_samples=off_blocks,inserted_off_camera_shadow_samples=inserted_off_blocks,native=st))
    return pictures,records,timeline,stats


def plates_for(w,h):
    y,x=np.mgrid[:h,:w]
    out=[]
    for i in range(3):
        p=np.stack([.22+.006*x+.013*i,.16+.009*y,.25+.012*((x+2*y)%9),np.ones_like(x)],-1).astype('f4')
        p[0,0,2]=-0.;out.append(p)
    return out


def run(exe,out):
    out.mkdir(parents=True,exist_ok=False);report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=300.) as k:
        report['frustum']=frustum(k)
        geo,native,proof=compare_stream(k,curved());report['curved']=proof
        report['actual_native_depth']=native_depth(k,geo,native)
        repeat=k.call(G,curve_source=curved());assert repeat['stream']==native['stream']
        report['deterministic_stream_exact']=True
        w,h=48,28;plates=plates_for(w,h);src=out/'reviewed-photo';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
        a=authored(src,digest,out/'native-curve',w,h)
        _,rec,replay,stats=compare_shot(k,a,plates,manifest,out,RATE,[geo],[proof],offcamera=True)
        assert all(r['independent_foreground_samples']>0 and r['independent_receiver_blocked']>0 for r in rec)
        report.update(registered=rec,timeline=replay,geometry=stats)
        bad={}
        def reject(name,edit):
            q=copy.deepcopy(a);q['output_dir']=str(out/('refuse-'+name));edit(q)
            try:k.call(C,**q)
            except KimoError as e:assert not Path(q['output_dir']).exists();bad[name]=str(e).splitlines()[0]
            else:raise AssertionError(name+' unexpectedly accepted')
        def strand(q):return q['curve_sources'][0]['strands'][0]
        reject('negative-radius',lambda q:strand(q)['knots'][0].update(radius=-.1))
        reject('negative-cubic-radius-control',lambda q:strand(q)['knots'][0].update(radius_tangent=-4.))
        reject('zero-tangent-cusp',lambda q:strand(q)['knots'][1].update(tangent=[0.,0.,0.]))
        reject('parallel-seam',lambda q:strand(q).update(seam_reference=strand(q)['knots'][0]['tangent']))
        reject('curvature-envelope',lambda q:[p.update(radius=10.,radius_tangent=0.) for p in strand(q)['knots']])
        reject('reversal',lambda q:strand(q)['knots'][0].update(tangent=[-1.,0.,0.]))
        reject('closed-endpoints',lambda q:strand(q)['knots'][-1].update(position=strand(q)['knots'][0]['position']))
        reject('unknown-transmission',lambda q:strand(q).update(transmission=.5))
        reject('nonrigid-placement',lambda q:q['curve_nodes'][0]['world'][0].__setitem__(0,2.))
        reject('nonrigid-rail',lambda q:q['animation']['nodes'][0].update(scale=dict(times=[0.],values=[[1.,2.,1.]])))
        reject('ambiguous-relative-source',lambda q:q['curve_nodes'][0].update(source=1))
        reject('uninstanced-source',lambda q:q['curve_sources'].append(curved()))
        def excess(q):
            s=strand(q);s['axial_steps_per_segment']=32;s['radial_sides']=32
            q['curve_sources'][0]['strands']=[copy.deepcopy(s) for _ in range(256)]
        reject('source-budget',excess)
        b=(out/'native-curve'/'manifest.json').read_bytes()
        try:k.call(C,**a)
        except KimoError:pass
        else:raise AssertionError('previous destination overwritten')
        assert b==(out/'native-curve'/'manifest.json').read_bytes()
        report['refusals']=bad
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

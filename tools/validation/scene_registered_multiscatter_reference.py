#!/usr/bin/env python3
"""Independent exact Fraction/dense finite-volume transport and sorted-plane
camera reconstruction. No native sweep, DDA, source radiance, or convergence
certificate is reused as the expected answer. Large grids use independent
assembled sparse directional systems; small grids use exact rational inversion."""
import argparse,copy,itertools,json,math
from fractions import Fraction as F
from pathlib import Path
import numpy as np
import OpenEXR
from scipy.sparse import coo_matrix
from scipy.sparse.linalg import splu
from scene_registered_sequence_reference import Kimo,KimoError,write_sequence,read,fname,sha,verify_package,mat
from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import calibration,apply,forward
from scene_registered_displacement_reference import camera_rays
from scene_registered_volume_reference import plate_values

D='solve_scene3d_multiscatter_volume'; C='render_scene3d_registered_multiscatter_volume_sequence'
RATE=(24000,1001); FIRST=101
CONTRACT='frozen_photo_terminal_separate_from_known_incoming_volume_boundary'


def volume(lo,hi,dims,density,ext,albedo,emission,boundary,dirs=24,it=100,tol=1e-10):
    return dict(bounds_min=list(lo),bounds_max=list(hi),dimensions=list(dims),
        density=np.asarray(density,'f4').reshape(-1).tolist(),extinction_per_density_unit=list(ext),
        scattering_albedo_rgb=list(albedo),emission_per_density_unit=np.asarray(emission,float).reshape(-1,3).tolist(),
        incoming_face_radiance=np.asarray(boundary,float).reshape(6,3).tolist(),directions=dirs,
        max_iterations=it,absolute_radiance_tolerance=tol)


def small(dirs=24):
    z,y,x=np.indices((2,2,3))
    rho=(.4+((x*3+y*5+z*7)%6)*.3).astype('f4');rho[1,0,1]=0
    emit=np.zeros(rho.shape+(3,));emit[0,0,0]=[2.1,.15,.025];emit[1,1,2]=[.015,.25,2.3]
    boundary=[[.28,.035,.016],[.012,.045,.32],[.04,.035,.02],[.01,.12,.05],[.03,.03,.03],[.05,.016,.01]]
    return volume([-.81,-.57,2.13],[.88,.69,3.78],[3,2,2],rho,[.9,.65,1.2],[.72,.55,.81],emit,boundary,dirs)


def directions(n):
    patterns={8:set(itertools.permutations([1,1,1])),24:set(itertools.permutations([1,1,3])),48:set(itertools.permutations([1,2,3]))}[n]
    # Independent order; comparisons are sets, not rely on native ordering.
    return np.array([np.array(p)/math.sqrt(sum(v*v for v in p))*s for p in sorted(patterns)
                     for s in itertools.product([-1,1],repeat=3)])


def coefficients(v):
    dims=np.array(v['dimensions']);lo=v['bounds_min'];hi=v['bounds_max']
    # Represented coordinate construction audited independently, including
    # forced exact last plane; not equal nominal widths after roundoff.
    planes=[np.array([lo[a]+(hi[a]-lo[a])*(i/int(dims[a])) if i!=dims[a] else hi[a]
                    for i in range(int(dims[a])+1)]) for a in range(3)]
    z,y,x=np.indices(tuple(dims[::-1]));xyz=np.stack([x,y,z],-1).reshape(-1,3)
    widths=np.column_stack([np.diff(planes[a])[xyz[:,a]] for a in range(3)])
    area=widths[:,[1,0,0]]*widths[:,[2,2,1]];vol=widths[:,0]*area[:,0]
    dens=np.array(v['density'],'f4').astype(float)
    ext=dens[:,None]*v['extinction_per_density_unit'];scat=ext*np.array(v['scattering_albedo_rgb'])
    emit=dens[:,None]*np.array(v['emission_per_density_unit'])
    return dict(planes=planes,xyz=xyz,area=area,vol=vol,ext=ext,scat=scat,emit=emit,
        E=ext*vol[:,None],S=scat*vol[:,None],Q=emit*vol[:,None],dims=dims)


def topology(co,d):
    xyz=co['xyz'];dims=co['dims'];strides=np.array([1,dims[0],dims[0]*dims[1]])
    # Neighbor of the arriving ray: no ordered sweep.
    up=xyz-np.sign(d).astype(int);idx=np.arange(len(xyz))
    inside=(up>=0)&(up<dims)
    ids=idx[:,None]-np.sign(d).astype(int)*strides
    down=xyz+np.sign(d).astype(int)
    outward=(down<0)|(down>=dims)
    face=np.abs(d)*co['area']
    incoming=2*np.arange(3)+(d<0)
    return inside,ids,outward,face,incoming


def exact_linear(A,B):
    """Independent rational Gauss-Jordan for multiple RHS."""
    n=len(A);m=len(B[0]);aug=[list(a)+list(b) for a,b in zip(A,B)]
    for j in range(n):
        pivot=next(k for k in range(j,n) if aug[k][j]);aug[j],aug[pivot]=aug[pivot],aug[j]
        q=aug[j][j];aug[j]=[x/q for x in aug[j]]
        for i in range(n):
            if i==j or not aug[i][j]:continue
            q=aug[i][j];aug[i]=[a-q*b for a,b in zip(aug[i],aug[j])]
    return [a[n:n+m] for a in aug]


def exact_oracle(v,co,dirs):
    """Eliminate each independent angular transport matrix, then directly
    invert the coupled mean equation over exact rationals of represented F64
    values. Verify exact discrete flux conservation, not a numeric tolerance."""
    n=len(co['vol']);N=len(dirs)
    direct=np.zeros((n,3));mean=np.zeros((n,3));first=np.zeros((n,3))
    eq=[];exact_mean=[];exact_direct=[]
    Bdry=np.array(v['incoming_face_radiance'])
    for c in range(3):
        mats=[];rhs=[];ins=F(0);em=sum(F(float(q)) for q in co['Q'][:,c])
        for d in dirs:
            ok,ids,outward,face,inface=topology(co,d)
            A=[[F(0) for _ in range(n)] for _ in range(n)]
            B=[[F(0) for _ in range(n+1)] for _ in range(n)]
            for i in range(n):
                A[i][i]=F(float(co['E'][i,c]))+sum(F(float(f)) for f in face[i])
                B[i][0]=F(float(co['Q'][i,c]));B[i][i+1]=F(float(co['S'][i,c]))
                for a in range(3):
                    f=F(float(face[i,a]))
                    if ok[i,a]:A[i][int(ids[i,a])]-=f
                    else:
                        b=f*F(float(Bdry[inface[a],c]));B[i][0]+=b;ins+=b
            M=exact_linear(A,B);mats.append((M,outward,face))
        bb=[sum(M[i][0] for M,_,_ in mats)/N for i in range(n)]
        MM=[[sum(M[i][j+1] for M,_,_ in mats)/N for j in range(n)] for i in range(n)]
        m=[row[0] for row in exact_linear([[F(i==j)-MM[i][j] for j in range(n)] for i in range(n)],[[q] for q in bb])]
        first[:,c]=[float(bb[i]+sum(MM[i][j]*bb[j] for j in range(n))) for i in range(n)]
        direct[:,c]=[float(q) for q in bb];mean[:,c]=[float(q) for q in m]
        exact_mean.append(m);exact_direct.append(bb)
        abs_energy=sum((F(float(co['E'][i,c]))-F(float(co['S'][i,c])))*m[i] for i in range(n))
        out_energy=F(0)
        for M,outward,face in mats:
            for i in range(n):
                I=M[i][0]+sum(M[i][j+1]*m[j] for j in range(n))
                out_energy+=sum(F(float(face[i,a]))*I for a in range(3) if outward[i,a])
        ins/=N;out_energy/=N
        assert ins+em==abs_energy+out_energy
        eq.append(dict(incoming=ins,emitted=em,absorbed=abs_energy,escaped=out_energy))
    return direct,mean,first,eq,exact_mean,exact_direct


def sparse_oracle(v,co,dirs):
    """Assemble full independent directional matrices and use sparse LU,
    with angular fixed point independently converged much tighter than native
    request. No native ordered upwind sweep or interval results reused."""
    n=len(co['vol']);N=len(dirs);b=np.array(v['incoming_face_radiance'])
    base=np.zeros((n,3));mean=np.zeros((n,3));one=np.zeros((n,3))
    for c in range(3):
        matrices=[]
        for d in dirs:
            ok,ids,_,face,inface=topology(co,d);idx=np.arange(n)
            rows=[idx];cols=[idx];vals=[co['E'][:,c]+face.sum(1)]
            rhs=co['Q'][:,c].copy()
            for ax in range(3):
                mask=ok[:,ax]
                rows.append(idx[mask]);cols.append(ids[mask,ax]);vals.append(-face[mask,ax])
                rhs[~mask]+=face[~mask,ax]*b[inface[ax],c]
            A=coo_matrix((np.concatenate(vals),(np.concatenate(rows),np.concatenate(cols))),shape=(n,n)).tocsc()
            matrices.append((splu(A,permc_spec='NATURAL'),rhs))
        def step(j):
            return sum((lu.solve(rhs+co['S'][:,c]*j) for lu,rhs in matrices),np.zeros(n))/N
        base[:,c]=step(np.zeros(n));one[:,c]=step(base[:,c]);m=one[:,c]
        for i in range(300):
            nxt=step(m)
            if np.max(abs(nxt-m))<2e-13:break
            m=nxt
        else:raise AssertionError('independent sparse transport unresolved')
        mean[:,c]=nxt
    return base,mean,one


def verify_solution(v,s,exact=False):
    co=coefficients(v);dirs=directions(v['directions'])
    actual_dirs=np.array(s['directions'])
    assert {tuple(q) for q in actual_dirs}=={tuple(q) for q in dirs}
    native_cells=s['cells']
    # Strict ABI of represented optical and conservative area/volume coefficients.
    for key,field in [('vol','volume'),('area','face_areas'),('ext','extinction'),('scat','scattering'),('emit','emission'),
                      ('E','extinction_volume'),('S','scattering_volume'),('Q','emission_volume')]:
        np.testing.assert_array_equal(np.array([c[field] for c in native_cells]),co[key])
    bnd=np.array(s['mean_absolute_error_upper_rgb'])
    assert np.all(bnd<=v['absolute_radiance_tolerance']) and s['iterations']<=v['max_iterations']
    assert s['actual_directional_channel_updates']==len(co['vol'])*len(dirs)*3*s['iterations']
    assert s['planned_directional_channel_updates']==len(co['vol'])*len(dirs)*3*v['max_iterations']
    assert all(0<=q<1 for q in s['contraction_q_upper_rgb'])
    reported=np.array(s['mean_radiance_rgb']);unsc=np.array(s['unscattered_mean_rgb'])
    if exact:
        base,mean,one,energy,em,eb=exact_oracle(v,co,dirs)
        rational=[max(abs(F(float(reported[i,c]))-em[c][i]) for i in range(len(reported))) for c in range(3)]
        assert all(err<=F(float(bnd[c])) for c,err in enumerate(rational))
        for c in range(3):
            for name,val in energy[c].items():
                bounds=s['energy'][name][c]
                # Check the certificate against the exact rational energy,
                # not merely the displayed approximate sum.
                assert F(float(bounds['lo']))<=val<=F(float(bounds['hi'])),(c,name,bounds,float(val))
        exact_err=[float(x) for x in rational];energy_json=[{k:float(val) for k,val in q.items()} for q in energy]
    else:
        base,mean,one=sparse_oracle(v,co,dirs);exact_err=None;energy_json=None
        assert np.all(np.max(abs(reported-mean),axis=0)<=bnd+2e-12)
    np.testing.assert_allclose(unsc,base,rtol=2e-13,atol=2e-13)
    np.testing.assert_allclose(reported,mean,rtol=0,atol=v['absolute_radiance_tolerance']+2e-12)
    metrics=dict(cells=len(co['vol']),directions=len(dirs),iterations=s['iterations'],
        independent_mean_max_abs=float(np.max(abs(reported-mean))),unscattered_mean_max_abs=float(np.max(abs(unsc-base))),
        exact_rational_error_rgb=exact_err,certified_discrete_mean_error_upper_rgb=bnd.tolist(),
        energy_exact_represented=energy_json,energy_balance_upper_rgb=s['energy']['balance_absolute_upper_rgb'],
        higher_order_mean_max=float(np.max(mean-one)),direct_mean_max=float(np.max(base)),
        mean_max=float(np.max(mean)),actual_directional_channel_updates=s['actual_directional_channel_updates'],
        planned_directional_channel_updates=s['planned_directional_channel_updates'])
    return co,mean,base,one,metrics


def authored(src,digest,out,w,h,vol,first=FIRST,rate=RATE,grid=2,calibrated=True,moving=True):
    scene=dict(sources=[],nodes=[],materials=[],lights=[],camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,
        sensor_height=1.,focal_length=1.,near=.1))
    a=dict(scene=scene,animation={},options=dict(receiver=dict(center=[0.,0.,6.5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[5.,4.]),
        pixel_grid=grid,photo_terminal_contract=CONTRACT),volume=vol,registration='per_frame_frozen_pinhole',
        shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    if moving:
        a['animation']['camera']=dict(eye=dict(times=[(first-1)*rate[1]/rate[0],(first+3)*rate[1]/rate[0]],
            values=[[-.075,.025,0.],[.081,-.037,0.]]))
    return apply(a,calibration(w,h)) if calibrated else a


def eye_at(a,f,rate):
    eye=a['scene']['camera']['eye'];r=a['animation'].get('camera',{}).get('eye')
    if r:eye=[np.interp(f*rate[1]/rate[0],r['times'],np.asarray(r['values'])[:,i]) for i in range(3)]
    return np.array(eye)


def intervals(co,o,d,near,far):
    """Intersect all independent planes, sort, then classify by midpoint.
    No native merge of ordered crossings or native cell indices."""
    lo=np.array([p[0] for p in co['planes']]);hi=np.array([p[-1] for p in co['planes']])
    parallel=d==0.;valid=np.all(~parallel|((o>=lo)&(o<hi)),axis=1)
    with np.errstate(divide='ignore',invalid='ignore'):
        aa=(lo-o)/d;bb=(hi-o)/d
    start=np.maximum(near,np.where(parallel,-np.inf,np.minimum(aa,bb)).max(1))
    end=np.minimum(far,np.where(parallel,np.inf,np.maximum(aa,bb)).min(1))
    valid&=end>start;start=np.where(valid,start,0.);end=np.where(valid,end,0.)
    ts=[start,end]
    for ax,p in enumerate(co['planes']):
        for v in p[1:-1]:
            with np.errstate(divide='ignore',invalid='ignore'):t=(v-o[ax])/d[:,ax]
            ts.append(np.where(~parallel[:,ax]&(t>start)&(t<end),t,end))
    ts=np.sort(np.stack(ts,axis=1),axis=1);length=np.diff(ts,axis=1)
    midpoint=o[None,None]+d[:,None]*((ts[:,:-1]+ts[:,1:])/2)[...,None]
    idx=np.stack([np.clip(np.searchsorted(co['planes'][a],midpoint[...,a],side='right')-1,0,co['dims'][a]-1) for a in range(3)],-1)
    cell=idx[...,0]+co['dims'][0]*(idx[...,1]+co['dims'][1]*idx[...,2])
    return length,cell


def photo_oracle(a,p,frame,rate,co,mean):
    h,w=p.shape[:2];g=a['options']['pixel_grid'];raw=camera_rays(a,w,h).reshape(-1,3);o=eye_at(a,frame,rate)
    norm=np.linalg.norm(raw,axis=1);d=raw/norm[:,None];nr=len(d)
    rec=a['options']['receiver'];z=rec['center'][2];far=(z-o[2])/d[:,2]
    hit=o[None]+far[:,None]*d
    # The fixture deliberately supports every ray that could hit a cell.
    inside=(abs(hit[:,0]-rec['center'][0])<=rec['half_size'][0])&(abs(hit[:,1]-rec['center'][1])<=rec['half_size'][1])
    base=np.broadcast_to(p[:,:,None,None,:3],(h,w,g,g,3)).reshape(nr,3).astype(float)
    rgb=np.empty_like(base);touch=np.zeros(nr,bool);count=0;occupied_intervals=0
    rho=np.array(a['volume']['density'],'f4').astype(float);maxopt=np.zeros(3)
    for begin in range(0,nr,2048):
        sl=slice(begin,min(begin+2048,nr))
        # Compute optical path *independently* far to near (native front to near sum).
        lengths,ids=intervals(co,o,d[sl],a['scene']['camera']['near']*norm[sl],4e9*norm[sl])
        occ=(lengths>0)&(rho[ids]>0);occupied_intervals+=int(occ.sum())
        occupied=np.any(occ,axis=1);count+=int(occupied.sum());assert np.all(inside[sl][occupied])
        col=base[sl].copy();touched=np.zeros(len(col),bool)
        sigma=co['ext'][ids];j=co['emit'][ids]+co['scat'][ids]*mean[ids]
        tau=lengths[...,None]*sigma;maxopt=np.maximum(maxopt,tau.sum(axis=1).max(axis=0))
        for i in range(lengths.shape[1]-1,-1,-1):
            t=tau[:,i];ell=lengths[:,i,None];att=np.exp(-t)
            loss=-np.expm1(-t);k=ell*np.divide(loss,t,out=np.ones_like(t),where=t!=0)
            add=j[:,i]*k
            col=col*att+add
            touched|=np.any((att!=1)|(add!=0),axis=1)
        rgb[sl]=col;touch[sl]=touched
    result=p.copy();mask=touch.reshape(h,w,g,g).any(axis=(2,3))
    result[mask,:3]=rgb.reshape(h,w,g,g,3).mean(axis=(2,3))[mask]
    return result,mask,dict(primary_subsamples=nr,occupied_subsamples=count,occupied_intervals=occupied_intervals,
        camera_transport_channel_updates=3*occupied_intervals,exact_outside_pixels=int((~mask).sum()),
        max_camera_optical_depth_rgb=maxopt.tolist())


def calibrated_camera_depth_bounds(a,p,frame,rate,co,lens_stats):
    """Independent geometry enclosure from the existing 1e-7 pixel inverse
    contract, not a fitted optical-depth tolerance. Each raw ideal camera
    direction has z=1. For positive ray parameter t (camera depth), possibly
    inside a voxel means its uncertain x/y interval intersects the slab;
    certainly inside means that whole interval is inside. These two sets
    enclose the physical length in that voxel for *every* admitted direction,
    including rays very close to an edge or parallel to a slab. Summing the
    nonnegative extinction-depth bounds encloses each ray and its maximum.
    Only the existing 2e-12 floating arithmetic allowance is used outside
    this geometric interval.
    """
    l=a['calibrated_lens'];h,w=p.shape[:2];g=a['options']['pixel_grid']
    y,x,sy,sx=np.indices((h,w,g,g))
    targets=np.stack([x+(sx+.5)/g,y+(sy+.5)/g],-1).reshape(-1,2)
    raw=camera_rays(a,w,h).reshape(-1,3);o=eye_at(a,frame,rate)
    n=len(raw);f=l['focal_px'];radius=l['certified_radius']
    max_native_pixel_error=1e-7
    assert 0<=lens_stats['max_inverse_error_bound_px']<=max_native_pixel_error
    assert lens_stats['stored_samples']==n
    # For these independently authored nonnegative radial coefficients the
    # radial part of J has eigenvalues >=1. Gershgorin bounds the magnitude
    # of the symmetric tangential perturbation by this row sum on the disk.
    assert l['k1']>=0 and l['k2']>=0
    p1,p2=abs(l['p1']),abs(l['p2'])
    min_j=1-radius*max(4*p1+8*p2,8*p1+4*p2)
    assert min_j>0 and np.all(np.linalg.norm(raw[:,:2],axis=1)<radius)
    ideal=raw[:,:2]*f+[l['cx_px'],l['cy_px']]
    residual=np.linalg.norm(forward(l,ideal)-targets,axis=1).max()
    # Independent inverse numerical residual plus its floating evaluation
    # allowance, using the independently proven strong monotonicity bound.
    oracle_pixel_error=(residual+2e-12)/min_j
    epsilon=(max_native_pixel_error+oracle_pixel_error)/f
    lo=raw[:,:2]-epsilon;hi=raw[:,:2]+epsilon
    minabs=np.maximum(0.,np.maximum(lo,-hi))
    maxabs=np.maximum(abs(lo),abs(hi))
    norm_lo=np.sqrt(1.+np.sum(minabs**2,axis=1))
    norm_hi=np.sqrt(1.+np.sum(maxabs**2,axis=1))
    # The separately checked center interpolation error is <=1e-15 world
    # units. This also covers the center calculation's represented division.
    oerr=2e-15
    omin=o-oerr;omax=o+oerr
    tau_lo=np.zeros((n,3));tau_hi=np.zeros((n,3))
    def restrict(start,end,k,b):
        # Solve k*t <= b on an existing per-ray positive t interval.
        roots=np.divide(b,k,out=np.zeros_like(k),where=k!=0)
        start=np.where(k<0,np.maximum(start,roots),start)
        end=np.where(k>0,np.minimum(end,roots),end)
        end=np.where((k==0)&(b<0),-np.inf,end)
        return start,end
    for xyz,sigma in zip(co['xyz'],co['ext']):
        if not np.any(sigma):continue
        a0=np.array([co['planes'][i][xyz[i]] for i in range(3)])
        b0=np.array([co['planes'][i][xyz[i]+1] for i in range(3)])
        # z=1 is exact; every fixture cell lies beyond near and before far.
        possible=(max(a['scene']['camera']['near'],a0[2]-omax[2]),min(4e9,b0[2]-omin[2]))
        certain=(max(a['scene']['camera']['near'],a0[2]-omin[2]),min(4e9,b0[2]-omax[2]))
        for ax in range(2):
            possible=restrict(*possible,lo[:,ax],b0[ax]-omin[ax])
            possible=restrict(*possible,-hi[:,ax],omax[ax]-a0[ax])
            certain=restrict(*certain,hi[:,ax],b0[ax]-omax[ax])
            certain=restrict(*certain,-lo[:,ax],omin[ax]-a0[ax])
        min_len=np.maximum(0.,certain[1]-certain[0])*norm_lo
        max_len=np.maximum(0.,possible[1]-possible[0])*norm_hi
        tau_lo+=min_len[:,None]*sigma;tau_hi+=max_len[:,None]*sigma
    lower=tau_lo.max(axis=0);upper=tau_hi.max(axis=0)
    assert np.all(lower<=upper)
    return lower,upper,dict(native_inverse_bound_px=lens_stats['max_inverse_error_bound_px'],
        native_allowed_inverse_bound_px=max_native_pixel_error,independent_inverse_residual_px=float(residual),
        independent_inverse_error_bound_px=float(oracle_pixel_error),independent_min_jacobian_bound=float(min_j),
        maximum_optical_depth_lower_rgb=lower.tolist(),maximum_optical_depth_upper_rgb=upper.tolist())


def compare_shot(k,a,plates,manifest,rate,exact=False):
    r=k.call(C,**a);dest=Path(a['output_dir'])
    co,mean,base,one,sol=verify_solution(a['volume'],r['solution'],exact)
    pics,replay=verify_package(k,r,dest,plates,manifest,first=manifest['first_frame'],rate=rate)
    assert r['actual_camera_grid_work']<=r['planned_camera_grid_work']
    assert r['actual_camera_transport_channel_updates']<=r['planned_camera_transport_channel_updates']
    assert not r['continuous_transport_error_certified'] and not r['embedded_surface_coupling'] and not r['inferred_plate_illumination']
    metrics=[]
    for i,(photo,pic) in enumerate(zip(plates,pics)):
        f=manifest['first_frame']+i;want,mask,counts=photo_oracle(a,photo,f,rate,co,mean)
        # Whole independently calculated raster with allowance for the discrete
        # solution bound and two final F32 ULPs relative to the independent path.
        diff=abs(pic.astype(float)-want.astype(float))
        tolerance=2*np.spacing(want.astype('f4')).astype(float)+max(r['solution']['mean_absolute_error_upper_rgb'])
        assert np.all(diff<=tolerance+2e-12),float(diff.max())
        np.testing.assert_array_equal(pic[~mask].view('u4'),photo[~mask].view('u4'))
        st=r['frame_stats'][i]['stats'];fp=r['frame_plan'][i]
        np.testing.assert_allclose(fp['camera_at_center']['eye'],eye_at(a,f,rate),rtol=0,atol=1e-15)
        assert fp['center_seconds']==f*rate[1]/rate[0] and fp['frame']==f
        for key in ('primary_subsamples','occupied_subsamples','occupied_intervals','camera_transport_channel_updates'):
            assert st[key]==counts[key],(key,st[key],counts[key])
        native_depth=np.array(st['max_camera_optical_depth_rgb']);independent_depth=np.array(counts['max_camera_optical_depth_rgb'])
        if a.get('calibrated_lens'):
            lower,upper,enclosure=calibrated_camera_depth_bounds(a,photo,f,rate,co,r['calibrated_lens_stats'])
            assert np.all(independent_depth>=lower-2e-12) and np.all(independent_depth<=upper+2e-12)
            assert np.all(native_depth>=lower-2e-12) and np.all(native_depth<=upper+2e-12),(native_depth,lower,upper)
            enclosure.update(native_minus_independent_rgb=(native_depth-independent_depth).tolist(),
                maximum_interval_width_rgb=(upper-lower).tolist())
            counts['calibrated_optical_depth_enclosure']=enclosure
        else:
            np.testing.assert_allclose(native_depth,independent_depth,rtol=0,atol=2e-12)
        first,_,_=photo_oracle(a,photo,f,rate,co,base) # single-scatter camera reconstruction from unscattered angular field
        higher=np.max(pic.astype(float)-first.astype(float),axis=-1)
        metrics.append(dict(frame=f,max_abs_rgb=float(diff.max()),exact_words=int((pic.view('u4')==want.view('u4')).sum()),
            total_words=pic.size,independent=counts,native=st,higher_than_independent_single_scatter_pixels=int((higher>1e-5).sum()),
            higher_than_independent_single_scatter_peak=float(higher.max())))
    return pics,metrics,replay,sol


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True);report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        exact=[]
        for dirs in [8,24,48]:
            v=small(dirs);s=k.call(D,volume=v)['solution']
            _,_,_,_,metrics=verify_solution(v,s,True)
            assert metrics['higher_order_mean_max']>.001
            exact.append(metrics)
        report['exact_rational_transport']=exact
        # Exact continuous isothermal radiative equilibrium for arbitrary
        # heterogeneous densities with nonzero absorption *and* scattering.
        # Isotropic incoming B and j_e=sigma_a*B yield I=J=B everywhere.
        v=small(24);B=np.array([.5,.25,.125]);v['extinction_per_density_unit']=[2.,4.,1.];v['scattering_albedo_rgb']=[.5,.75,.5]
        e=np.array(v['extinction_per_density_unit'])*(1-np.array(v['scattering_albedo_rgb']))*B
        v['emission_per_density_unit']=[e.tolist() if rho>0 else [0.,0.,0.] for rho in v['density']]
        v['incoming_face_radiance']=[B.tolist()]*6
        s=k.call(D,volume=v)['solution'];_,_,_,_,m=verify_solution(v,s,True)
        err=np.max(abs(np.array(s['mean_radiance_rgb'])-B),axis=0);assert np.all(err<=np.array(s['mean_absolute_error_upper_rgb'])+1e-15)
        report['continuous_isothermal_equilibrium']=dict(analytic=B.tolist(),max_abs_rgb=err.tolist(),proof=m)
        # Native registered actual world-axis depth, heterogeneous volume,
        # moving calibrated frozen center camera. Negative zero exterior.
        w,h=48,28;plates=[plate_values(FIRST+i,w,h) for i in range(3)]
        src=out/'reviewed-synthetic';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
        a=authored(src,digest,out/'native-multiscatter',w,h,small())
        pics,metrics,replay,sol=compare_shot(k,a,plates,manifest,RATE,True)
        assert all(q['higher_than_independent_single_scatter_pixels']>0 for q in metrics)
        report.update(registered=metrics,timeline=replay,registered_solver=sol)
        zero=copy.deepcopy(a);zero['output_dir']=str(out/'native-zero-density')
        zero['volume']['density']=[0.]*len(a['volume']['density']);zero['volume']['emission_per_density_unit']=[[0.]*3]*len(a['volume']['density'])
        zp,zm,zt,zs=compare_shot(k,zero,plates,manifest,RATE,True)
        assert all(np.array_equal(p.view('u4'),z.view('u4')) for p,z in zip(plates,zp))
        report.update(zero_density_exact_words=sum(p.size for p in plates),zero_density_timeline=zt)
        # One exact center ray, pure absorption/emission continuous slab
        # analytic independently of the discrete directional solve.
        w,h=17,17;photo=plate_values(0,w,h);src2=out/'slab-photo';m2,d2=write_sequence(src2,[photo],first=0,rate=RATE)
        v=volume([-.81,-.7,2.],[.81,.7,3.5],[1,1,1],[1.2],[.8,0.,.27],[0.,0.,0.],
            [[.18,.12,.04]],[[0.]*3]*6,8)
        slab=authored(src2,d2,out/'native-continuous-slab',w,h,v,first=0,grid=1,calibrated=False,moving=False)
        sp,sm,st,ss=compare_shot(k,slab,[photo],m2,RATE,True)
        tau=np.array(v['extinction_per_density_unit'])*np.float32(1.2)*1.5
        truth=photo[h//2,w//2,:3]*np.exp(-tau)+np.array(v['emission_per_density_unit'][0])*np.float32(1.2)*1.5*np.divide(-np.expm1(-tau),tau,out=np.ones(3),where=tau!=0)
        actual=sp[0][h//2,w//2,:3];assert np.max(abs(actual-truth))<1e-7
        report['continuous_absorption_emission_slab']=dict(analytic=truth.tolist(),actual=actual.tolist(),max_abs=float(np.max(abs(actual-truth))),timeline=st)
        def reject(name,edit,needle=None):
            q=copy.deepcopy(a);q['output_dir']=str(out/('refused-'+name));edit(q)
            try:k.call(C,**q)
            except KimoError as e:
                assert not Path(q['output_dir']).exists() and not list(out.glob('.kimo-verified-sequence-*'))
                if needle:assert needle in str(e),(name,str(e))
                report['refusals'][name]=str(e).splitlines()[0]
            else:raise AssertionError(name+' unexpectedly accepted')
        reject('nonconverged',lambda q:q['volume'].update(max_iterations=2),'unresolved_multiscatter_volume')
        reject('negative-boundary',lambda q:q['volume']['incoming_face_radiance'][0].__setitem__(0,-1.))
        reject('albedo-one',lambda q:q['volume']['scattering_albedo_rgb'].__setitem__(0,1.))
        reject('unknown-anisotropy',lambda q:q['volume'].update(phase_g=.3))
        reject('incomplete-emission',lambda q:q['volume']['emission_per_density_unit'].pop())
        reject('emission-in-vacuum',lambda q:q['volume']['emission_per_density_unit'][7].__setitem__(0,1.))
        def embed(q):
            q['scene']['sources']=[dict(kind='primitive',primitive=dict(kind='cube',size=[.5,.5,.5],subdivisions=1))]
            q['scene']['materials']=[mat()]
            q['scene']['nodes']=[dict(source=0,material=0,world=matrix(0,0,3.))]
        reject('embedded-surface',embed,'invalid_multiscatter_volume')
        reject('analytic-light',lambda q:q['scene']['lights'].append(dict(kind='directional',travel_direction=[0,0,1],radiance=[1,1,1])))
        reject('unknown-photo-boundary',lambda q:q['options'].update(photo_terminal_contract='inferred_plate_lighting'))
        reject('behind-terminal',lambda q:q['options']['receiver'].update(center=[0,0,3.]))
        reject('finite-terminal-support',lambda q:q['options']['receiver'].update(half_size=[.1,.1]))
        reject('clipped-volume',lambda q:q['scene']['camera'].update(near=2.5))
        reject('unsupported-shutter',lambda q:q['shutter'].update(samples=2,open_offset=-1,close_offset=1))
        reject('wrong-reviewed-manifest',lambda q:q.update(manifest_sha256='0'*64))
        def overbudget(q):
            q['volume'].update(dimensions=[16,16,16],density=[1.]*4096,emission_per_density_unit=[[0.,0.,0.]]*4096,
                directions=48,max_iterations=128)
        reject('bounded-directional-work',overbudget,'limit_exceeded')
        before=(out/'native-multiscatter'/'manifest.json').read_bytes()
        try:k.call(C,**a)
        except KimoError:pass
        else:raise AssertionError('verified previous destination overwritten')
        assert before==(out/'native-multiscatter'/'manifest.json').read_bytes()
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

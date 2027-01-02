#!/usr/bin/env python3
"""Independent actual finite-area diffuse radiosity: geometric patch lattice,
ray-plane linear intersection, high-order continuous quadrature, exact
rational solve of native represented exchange/area, SDK FLOAT32 output.
No native geometry transport or fixed-point iteration is the oracle."""
import argparse,copy,json,math
from fractions import Fraction
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_sequence_reference import Kimo,KimoError,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import calibration,apply
from scene_registered_displacement_reference import camera_rays,stream,unit

G='solve_scene3d_diffuse_radiosity';C='render_scene3d_registered_radiosity_sequence'
CONTRACT='additive_virtual_diffuse_emission_and_reflection_preserve_original_baseline'
FIRST=101;RATE=(24000,1001)


def triangle(x,y,z,scale,up=True):
    q=np.array([[-.55,-.45,0.],[.65,-.45,0.],[.05,.55,0.]])*scale+np.array([x,y,z])
    if not up:q=q[[0,2,1]]
    return q.astype('f4').astype(float)


def rectangle(x0,x1,y0,y1,z,up=True):
    q=np.array([[x0,y0,z],[x1,y0,z],[x1,y1,z],[x0,y1,z]],'f4').astype(float)
    fs=np.array([[0,1,2],[0,2,3]])
    if not up:fs=fs[:,[0,2,1]]
    return q[fs]


def source_from_faces(faces):
    faces=np.asarray(faces,'f4').reshape(-1,3,3)
    p=faces.reshape(-1,3);fs=np.arange(len(p),dtype='u4').reshape(-1,3)
    n=unit(np.cross(faces[:,1].astype(float)-faces[:,0],faces[:,2].astype(float)-faces[:,0]))
    t=unit(faces[:,1].astype(float)-faces[:,0])
    uv=np.tile([[0.,0.],[1.,0.],[0.,1.]],(len(faces),1)).astype('f4')
    return stream(p,uv,fs,np.repeat(n,3,axis=0).astype('f4'),np.repeat(np.column_stack([t,np.ones(len(t))]),3,axis=0).astype('f4'))


def authored_scene(groups):
    # Each group owns actual explicitly wound finite triangles and its
    # canonical one-sided Lambertian binding. Nodes preserve source order.
    sources=[];nodes=[];materials=[];bindings=[]
    for i,(faces,rho,E) in enumerate(groups):
        rho=list(rho);E=list(E)
        sources.append(source_from_faces(faces));nodes.append(dict(source=i,material=i,world=matrix(0,0,0)))
        materials.append(dict(mat(),albedo=rho,metallic=0.,roughness=1.,double_sided=False))
        bindings.append(dict(material=i,reflectance_rgb=rho,emitted_radiance=E))
    scene=dict(sources=sources,nodes=nodes,materials=materials,lights=[],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    return scene,bindings


def two_patch():
    return authored_scene([
        (triangle(0,0,0,1.,True),[.45,.5,.55],[3.,.4,.1]),
        (triangle(0,0,2.,1.,False),[.7,.65,.6],[.1,.2,.4])])


def chain(blocker=False,beyond=False):
    # A and C share a plane and normal: exact zero direct exchange.
    # B lies opposite and connects both. A emits, B scatters, C has
    # positive SECOND reflection although its first reflection is zero.
    groups=[(triangle(-.75,-.02,1.,.85,True),[.25,.3,.35],[4.,.8,.2]),
        (triangle(0.,.03,3.,.95,False),[.85,.7,.6],[0.,0.,0.]),
        (triangle(.8,.07,1.,.85,True),[.8,.8,.8],[0.,0.,0.])]
    if blocker:
        # +Z facing black blocker, A→B hits its opaque back. Fully cover
        # the midpoint projection of A and B between their actual planes.
        groups.append((rectangle(-1.10,.25,-.70,.72,2.,True),[0.,0.,0.],[0.,0.,0.]))
    if beyond:
        groups.append((rectangle(-.8,.8,-.7,.7,4.,True),[0.,0.,0.],[0.,0.,0.]))
    return authored_scene(groups)


def registered_groups():
    # A and C are coplanar camera-facing triangles, so C can only
    # receive A's light through off-camera B. B faces the known photo
    # receiver, so the old plate gets reflected virtual light, not A's
    # direct emission (A points toward the camera).
    return [
        (triangle(.60,-.25,3.4,1.05,False),[.25,.25,.25],[45.,1.2,.24]),
        (rectangle(-2.50,-1.16,-.77,.81,1.25,True),[.88,.84,.82],[0.,0.,0.]),
        (triangle(-.65,.24,3.4,1.0,False),[.85,.85,.85],[0.,0.,0.])]


def art_groups():
    # Two red/blue emitters, two off-camera diffuse reflectors, and a
    # central neutral faceted diamond receiving only reflected light.
    diamond=np.array([[0.,.06,3.4],[-.78,.64,3.4],[0.,1.20,3.4],[.78,.64,3.4]],'f4').astype(float)
    df=diamond[np.array([[0,1,2],[0,2,3]])]
    # Native Y-down world; reverse if necessary for camera-facing -Z.
    if np.cross(df[0,1]-df[0,0],df[0,2]-df[0,0])[2]>0:df=df[:,[0,2,1]]
    return [
        (rectangle(-1.50,-.38,-.95,-.22,3.4,False),[.25,.25,.25],[42.,.65,.12]),
        (rectangle(.38,1.50,-.95,-.22,3.4,False),[.25,.25,.25],[.12,1.3,42.]),
        (rectangle(-2.46,-1.13,-.80,.90,1.2,True),[.92,.84,.80],[0.,0.,0.]),
        (rectangle(1.13,2.46,-.80,.90,1.2,True),[.80,.88,.92],[0.,0.,0.]),
        (df,[.91,.91,.91],[0.,0.,0.])]


def cfg(n=4,max_iterations=96,tol=1e-10):
    return dict(subdivisions=n,max_iterations=max_iterations,max_absolute_error=tol)


def actual_patches(scene,roles):
    tris=[];materials=[]
    for node in scene['nodes']:
        s=scene['sources'][node['source']]['stream'];p=np.array([q['position'] for q in s['vertices']],'f4').astype(float)
        m=np.array(node['world'],float);p=(p@m[:3,:3].T+m[:3,3]).astype('f4').astype(float)
        fs=np.array(s['indices']);tris.extend(p[fs]);materials.extend([node['material']]*len(fs))
    triangles=np.array(tris);m=np.array(materials);raw=np.cross(triangles[:,1]-triangles[:,0],triangles[:,2]-triangles[:,0])
    area=.5*np.linalg.norm(raw,axis=-1);normal=unit(raw)
    rho=np.array([r['reflectance_rgb'] for r in roles])[m];E=np.array([r['emitted_radiance'] for r in roles])[m]
    return triangles,area,normal,m,rho,E


def lattice(tris,n):
    # Independently enumerate vertices of integer barycentric subdivision
    # cells and average each actual finite triangular cell.
    uv=[]
    for i in range(n):
        for j in range(n-i):
            uv.append(np.array([[i,j],[i+1,j],[i,j+1]],float).mean(axis=0)/n)
            if i+j+1<n:uv.append(np.array([[i+1,j],[i,j+1],[i+1,j+1]],float).mean(axis=0)/n)
    uv=np.array(uv);assert len(uv)==n*n
    a,b,c=np.moveaxis(tris,1,0)
    return a[:,None]+(b-a)[:,None]*uv[None,:,0:1]+(c-a)[:,None]*uv[None,:,1:2]


def ray_plane(tri,o,d):
    """Direct plane intersection and Gram barycentrics independently from
    native watertight sheared-triangle edge intersection."""
    a,b,c=tri;e=b-a;f=c-a;n=np.cross(e,f)
    de=np.sum(d*n,axis=-1);nu=np.sum((a-o)*n,axis=-1)
    ee=e@e;ef=e@f;ff=f@f;den=ee*ff-ef*ef
    with np.errstate(divide='ignore',invalid='ignore'):
        t=nu/de;q=o+d*t[...,None]-a
        u=(ff*np.sum(q*e,axis=-1)-ef*np.sum(q*f,axis=-1))/den
        v=(ee*np.sum(q*f,axis=-1)-ef*np.sum(q*e,axis=-1))/den
    return t,(de!=0)&(u>=0)&(v>=0)&(u+v<=1)


def blocked(tris,o,d,end,skip=()):
    result=np.zeros(d.shape[:-1],bool)
    for i,tri in enumerate(tris):
        if i in skip:continue
        t,inside=ray_plane(tri,o,d);result|=inside&(t>=0.)&(t<=end)
    return result


def exchange(scene,roles,n):
    tris,area,normal,materials,rho,E=actual_patches(scene,roles)
    samples=lattice(tris,n);count=len(tris);Gmat=np.zeros((count,count))
    candidates=possible=positive=blocks=visible=0
    for i in range(count):
        for j in range(i+1,count):
            if np.max((tris[j]-tris[i,0])@normal[i])<=0 or np.max((tris[i]-tris[j,0])@normal[j])<=0:continue
            possible+=1
            p=np.repeat(samples[i],n*n,axis=0);q=np.tile(samples[j],(n*n,1));d=q-p;length=np.linalg.norm(d,axis=-1);d/=length[:,None]
            ci=np.maximum(0.,d@normal[i]);cj=np.maximum(0.,-d@normal[j]);elig=(ci>0)&(cj>0)
            candidates+=len(d);positive+=int(elig.sum())
            b=blocked(tris,p[elig],d[elig],length[elig],skip=(i,j))
            blocks+=int(b.sum());visible+=int((~b).sum())
            fac=area[i]*area[j]/(n**4*math.pi)*ci[elig]*cj[elig]/length[elig]**2
            Gmat[i,j]=Gmat[j,i]=fac[~b].sum()
    detail=dict(tested_triangle_pairs=count*(count-1)//2,mutually_facing_possible_pairs=possible,
        quadrature_candidates=candidates,positive_finite_connections=positive,blocked_finite_connections=blocks,
        visible_finite_connections=visible)
    F=Gmat/area[:,None];assert np.max(F.sum(axis=1))<=1.
    sols=np.column_stack([np.linalg.solve(np.eye(count)-rho[:,c,None]*F,E[:,c]) for c in range(3)])
    first=E+rho*(F@E)
    return dict(tris=tris,area=area,normal=normal,materials=materials,rho=rho,E=E,G=Gmat,F=F,sol=sols,first=first,
        samples=samples,detail=detail)


def exact_certificate(native):
    """Exact rational solve of *represented* native exchange and area, not
    vectorized continuous approximation; independently verifies directed
    residual, contraction, and energy bounds over every represented patch."""
    Fr=Fraction.from_float
    A=[Fr(float(q['area'])) for q in native['patches']]
    Gm=[[Fr(float(x)) for x in row] for row in native['exchange_matrix']]
    rho=[[Fr(float(x)) for x in q['reflectance_rgb']] for q in native['patches']]
    E=[[Fr(float(x)) for x in q['emitted_radiance']] for q in native['patches']]
    L=[[Fr(float(x)) for x in q['converged_radiance']] for q in native['patches']]
    n=len(A);rows=[sum(r)/a for r,a in zip(Gm,A)];q=max(rho[i][c]*rows[i] for i in range(n) for c in range(3))
    assert all(r<=Fr(float(p['certified_row_sum_upper']))<=1 for r,p in zip(rows,native['patches']))
    assert q<=Fr(float(native['contraction_upper']))<1
    assert all(Gm[i][j]==Gm[j][i] for i in range(n) for j in range(n))
    residual=max(abs(E[i][c]+rho[i][c]*sum(Gm[i][j]*L[j][c] for j in range(n))/A[i]-L[i][c]) for i in range(n) for c in range(3))
    assert residual<=Fr(float(native['residual_abs_upper']))
    bound=Fr(float(native['discrete_radiance_error_upper']))
    assert residual/(1-q)<=bound
    worst=Fraction(0)
    roots=np.zeros((n,3),float)
    for c in range(3):
        # Exact rational Gaussian elimination, no finite iteration or
        # native interval certificate code used to find the fixed point.
        m=[[Fraction(int(i==j))-rho[i][c]*Gm[i][j]/A[i] for j in range(n)]+[E[i][c]] for i in range(n)]
        for i in range(n):
            r=next(r for r in range(i,n) if m[r][i]);m[i],m[r]=m[r],m[i]
            a=m[i][i];m[i]=[v/a for v in m[i]]
            for j in range(n):
                if j!=i and m[j][i]:
                    a=m[j][i];m[j]=[v-a*w for v,w in zip(m[j],m[i])]
        truth=[row[-1] for row in m];roots[:,c]=[float(x) for x in truth]
        worst=max(worst,max(abs(x-L[i][c]) for i,x in enumerate(truth)))
        emitted=sum(A[i]*E[i][c] for i in range(n))
        escaped=sum((A[i]-sum(Gm[i]))*L[i][c] for i in range(n))
        absorbed=sum((1-rho[i][c])*sum(Gm[i][j]*L[j][c] for j in range(n)) for i in range(n))
        bal=abs(emitted-escaped-absorbed);pi_up=Fr(math.nextafter(math.pi,math.inf))
        assert bal*pi_up<=Fr(float(native['energy']['certified_balance_abs_upper_rgb'][c]))
        assert bal*pi_up<=Fr(float(native['energy']['equation_residual_flux_upper']))
    assert worst<=bound,(float(worst),float(bound))
    return roots,dict(exact_rational_residual=float(residual),exact_rational_solution_error=float(worst),certified_error=float(bound),
        exact_contraction=float(q),certified_contraction=native['contraction_upper'])


def compare_solution(native,scene,roles,n):
    ind=exchange(scene,roles,n);p=native['patches'];N=len(p)
    assert native['patch_count']==N==len(ind['tris'])
    np.testing.assert_array_equal([q['actual_world_points'] for q in p],ind['tris'])
    np.testing.assert_array_equal([q['material'] for q in p],ind['materials'])
    np.testing.assert_allclose([q['area'] for q in p],ind['area'],atol=1e-12,rtol=0.)
    np.testing.assert_allclose([q['geometric_normal'] for q in p],ind['normal'],atol=1e-12,rtol=0.)
    ng=np.array(native['exchange_matrix']);np.testing.assert_array_equal(ng.view('u8'),ng.T.copy().view('u8'))
    np.testing.assert_allclose(ng,ind['G'],atol=1e-12,rtol=3e-12)
    for k,v in ind['detail'].items():assert native['exchange_stats'][k]==v,(k,native['exchange_stats'][k],v)
    np.testing.assert_allclose([q['first_reflection_radiance'] for q in p],ind['first'],atol=1e-10,rtol=0.)
    roots,cert=exact_certificate(native)
    L=np.array([q['converged_radiance'] for q in p])
    err=float(np.max(abs(L-ind['sol'])))
    assert err<=native['discrete_radiance_error_upper']+2e-10,(err,native['discrete_radiance_error_upper'])
    assert np.max(abs(roots-ind['sol']))<2e-10
    return ind,dict(max_independent_exchange_error=float(abs(ng-ind['G']).max()),max_independent_solution_error=err,
        exact_discrete_certificate=cert,actual=native,independent_exchange=ind['G'].tolist())


def solve(k,scene,roles,n=4,max_iterations=96,tol=1e-10):
    native=k.call(G,scene=scene,radiosity_materials=roles,radiosity=cfg(n,max_iterations,tol))['solution']
    return compare_solution(native,scene,roles,n)


def continuous_exchange(tris,area,normal,order=24):
    # Independent high-order tensor-product Gauss-Legendre Duffy map
    # to the actual finite triangles. For separated parallel triangles
    # this is a smooth integration witness, not the native finite grid.
    x,w=np.polynomial.legendre.leggauss(order);x=(x+1)/2;w=w/2
    u,v=np.meshgrid(x,x,indexing='ij');u=u.ravel();v=v.ravel()
    ww=(w[:,None]*w[None,:]).ravel()*(1-u)
    a,b,c=tris[0];p=a+u[:,None]*(b-a)+((1-u)*v)[:,None]*(c-a)
    a,b,c=tris[1];q=a+u[:,None]*(b-a)+((1-u)*v)[:,None]*(c-a)
    d=q[None]-p[:,None];length=np.linalg.norm(d,axis=-1);d/=length[...,None]
    fac=np.maximum(0.,d@normal[0])*np.maximum(0.,-d@normal[1])/length**2/math.pi
    return float(np.sum(fac*ww[:,None]*ww[None,:])*(2*area[0])*(2*area[1]))


def analytic_two(k):
    scene,roles=two_patch();tr,A,n,*_=actual_patches(scene,roles)
    g=continuous_exchange(tr,A,n,24);g2=continuous_exchange(tr,A,n,18)
    assert abs(g-g2)<1e-12
    results=[]
    for sub in (2,4,8,16):
        ind,rec=solve(k,scene,roles,sub)
        F=ind['F'];rho=ind['rho'];E=ind['E'];a=rho[0]*F[0,1];b=rho[1]*F[1,0]
        x=(E[0]+a*E[1])/(1-a*b);y=E[1]+b*x
        assert np.max(abs(np.array([x,y])-ind['sol']))<1e-12
        results.append(dict(subdivisions=sub,continuous_exchange=g,continuous_quadrature_error=abs(ind['G'][0,1]-g),
            closed_form_error=float(np.max(abs(np.array([x,y])-ind['sol']))),proof=rec))
    assert all(a['continuous_quadrature_error']>b['continuous_quadrature_error'] for a,b in zip(results,results[1:]))
    return results


def three_patch(k):
    scene,roles=chain();ind,rec=solve(k,scene,roles,4)
    assert ind['G'][0,2]==0. and np.all(ind['first'][2]==0.) and np.all(ind['sol'][2]>0.)
    blocked_scene,blocked_roles=chain(blocker=True);b,br=solve(k,blocked_scene,blocked_roles,4)
    assert b['G'][0,1]==0. and np.all(b['sol'][2]==0.) and b['detail']['blocked_finite_connections']>0
    far_scene,far_roles=chain(beyond=True);f,fr=solve(k,far_scene,far_roles,4)
    np.testing.assert_array_equal(ind['G'],f['G'][:3,:3]);np.testing.assert_array_equal(ind['sol'],f['sol'][:3])
    assert np.max(abs(np.array([q['converged_radiance'] for q in rec['actual']['patches']])-np.array([q['converged_radiance'] for q in fr['actual']['patches'][:3]])))==0.
    return dict(first_bounce_target=ind['first'][2].tolist(),converged_target=ind['sol'][2].tolist(),
        behind_endpoint_invariant=True,clear=rec,blocked=br,behind=fr)


def authored(src,digest,out,w,h,first=FIRST,rate=RATE,grid=2,calibrated=True,groups=None,n=4):
    scene,roles=authored_scene(registered_groups() if groups is None else groups)
    a=dict(scene=scene,animation={},radiosity_materials=roles,radiosity=cfg(n),
        options=dict(receiver=dict(center=[0.,0.,5.8],normal=[0,0,-1],u_axis=[1,0,0],half_size=[2.6,1.65]),
            reflectance_rgb=[.62,.66,.70],photo_light_contract=CONTRACT,pixel_grid=grid),
        registration='per_frame_frozen_pinhole',shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    return apply(a,calibration(w,h)) if calibrated else a


def photo_oracle(a,plate,ind,certificate):
    h,w=plate.shape[:2];d=camera_rays(a,w,h);shape=d.shape[:-1];d=d.reshape(-1,3);o=np.zeros_like(d)
    tris=ind['tris'];normal=ind['normal'];L=ind['sol'];E=ind['E']
    nearest=np.full(len(d),4e9);ids=np.full(len(d),-1)
    for i,tri in enumerate(tris):
        t,inside=ray_plane(tri,o,d);hit=inside&(t>=.1)&(t<nearest)
        nearest=np.where(hit,t,nearest);ids=np.where(hit,i,ids)
    rec=a['options']['receiver'];z=rec['center'][2];p=d*z
    plane=(abs(p[:,0]-rec['center'][0])<=rec['half_size'][0])&(abs(p[:,1]-rec['center'][1])<=rec['half_size'][1])
    fg=(ids>=0)&(~plane|(nearest<z));receiver=plane&~fg
    front=fg.copy();front[fg]=(np.sum(d[fg]*normal[ids[fg]],axis=-1)<0)
    rgb=np.broadcast_to(plate[:,:,None,None,:3],(*shape,3)).reshape(-1,3).astype(float).copy()
    rgb[fg]=0.;rgb[front]=L[ids[front]]
    rho=np.array(a['options']['reflectance_rgb'])
    photo=np.zeros_like(rgb);groups=candidates=positive=blocks=visible=0
    recv=np.flatnonzero(receiver)
    if np.any(rho):
        groups=len(recv)*len(tris)
        for j,tri in enumerate(tris):
            if np.all(L[j]==0) and certificate==0.:continue
            pos=recv[((p[recv]-tri[0])@normal[j])>0.]
            weight=ind['area'][j]/len(ind['samples'][j])
            for target in ind['samples'][j]:
                delta=target-p[pos];dist=np.linalg.norm(delta,axis=-1);direction=delta/dist[:,None]
                emit=np.maximum(0.,-direction@normal[j]);receive=np.maximum(0.,-direction[:,2]);eligible=(emit>0)&(receive>0)
                candidates+=len(pos);positive+=int(eligible.sum());sel=pos[eligible]
                block=blocked(tris,p[sel],direction[eligible],dist[eligible],skip=(j,))
                blocks+=int(block.sum());visible+=int((~block).sum())
                fac=weight*emit[eligible]*receive[eligible]/dist[eligible]**2/math.pi
                photo[sel[~block]]+=fac[~block,None]*L[j]*rho
    rgb[receiver]+=photo[receiver]
    affected=np.broadcast_to(fg[:,None],rgb.shape)|(photo!=0.)
    rgb=rgb.reshape(*shape,3).mean(axis=(2,3)).astype('f4')
    touched=np.any(affected.reshape(*shape,3),axis=(2,3))
    rgb[~touched]=plate[...,:3][~touched]
    picture=np.concatenate([rgb,plate[...,3:4]],axis=-1)
    return picture,dict(primary_subsamples=len(d),visible_front_patch_subsamples=int(front.sum()),
        black_opaque_backface_subsamples=int((fg&~front).sum()),visible_emitting_patch_subsamples=int(np.any(E[ids[front]]!=0.,axis=1).sum()),
        visible_reflected_patch_subsamples=int(np.any(L[ids[front]]>E[ids[front]],axis=1).sum()),
        photo_receiver_subsamples=int(receiver.sum()),outside_receiver_subsamples=int((~plane&~fg).sum()),
        photo_lit_subsamples=int(np.any(photo!=0.,axis=1).sum()),groups_tested=groups,sample_candidates=candidates,
        positive_finite_connections=positive,blocked_finite_connections=blocks,visible_finite_connections=visible,
        exact_outside_pixels=int((~np.any(touched,axis=-1)).sum())),touched


def compare_shot(k,a,plates,manifest,rate):
    result=k.call(C,**a);dest=Path(a['output_dir']);native=result['radiosity_solution']
    ind,proof=compare_solution(native,a['scene'],a['radiosity_materials'],a['radiosity']['subdivisions'])
    pictures,replay=verify_package(k,result,dest,plates,manifest,first=manifest['first_frame'],rate=rate)
    records=[]
    for i,(p,photo) in enumerate(zip(pictures,plates)):
        expected,counts,mask=photo_oracle(a,photo,ind,native['discrete_radiance_error_upper'])
        maxerr=float(np.max(abs(p.astype(float)-expected)))
        assert maxerr<2e-6,maxerr
        np.testing.assert_array_equal(p[~np.any(mask,axis=-1)].view('u4'),photo[~np.any(mask,axis=-1)].view('u4'))
        st=result['frame_stats'][i]['stats']
        for key,v in counts.items():
            if key=='exact_outside_pixels':continue
            target=st['photo'][key] if key in ('groups_tested','sample_candidates','positive_finite_connections','blocked_finite_connections','visible_finite_connections') else st[key]
            assert target==v,(key,target,v)
        records.append(dict(frame=manifest['first_frame']+i,max_abs_rgb=maxerr,exact_words=int((p.view('u4')==expected.view('u4')).sum()),total_words=p.size,
            independent=counts,native=st))
    assert result['solved_once_static_geometry']
    return pictures,records,replay,proof,ind


def control_no_reflection(a,out):
    q=copy.deepcopy(a);q['output_dir']=str(out)
    # Geometry and emission identical; remove all reflected radiance by
    # explicit zero diffuse reflectance. No later picture manipulation.
    for role in q['radiosity_materials']:
        role['reflectance_rgb']=[0.,0.,0.]
        q['scene']['materials'][role['material']]['albedo']=[0.,0.,0.]
    return q


def plate_values(w,h):
    y,x=np.mgrid[:h,:w];out=[]
    for i in range(3):
        p=np.stack([.17+.008*x+.012*i,.14+.013*y,.24+.015*((x+y)%6),np.ones_like(x)],-1).astype('f4')
        p[0,0,2]=-0.;out.append(p)
    return out


def run(exe,out):
    out.mkdir(parents=True,exist_ok=False);report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=300.) as k:
        report['two_patch']=analytic_two(k);report['three_patch']=three_patch(k)
        w,h=40,24;plates=plate_values(w,h);src=out/'reviewed-photo';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
        a=authored(src,digest,out/'native-radiosity',w,h)
        pics,metrics,replay,proof,ind=compare_shot(k,a,plates,manifest,RATE)
        assert all(q['independent']['visible_reflected_patch_subsamples']>0 and q['independent']['photo_lit_subsamples']>0 for q in metrics)
        b=control_no_reflection(a,out/'native-direct-only')
        direct,controls,ct,cp,ci=compare_shot(k,b,plates,manifest,RATE)
        assert all(q['independent']['photo_lit_subsamples']==0 for q in controls)
        assert all(np.any(x.view('u4')!=y.view('u4')) for x,y in zip(pics,direct))
        report.update(registered=metrics,timeline=replay,registered_solution=proof,direct_only=controls,direct_timeline=ct,
            direct_control_solution=cp)
        # An actual directly visible geometric back is black opaque even
        # when its opposite face is strongly emitting toward the photo.
        z=out/'backside-source';m,dig=write_sequence(z,plates[:1],first=FIRST,rate=RATE)
        back=authored(z,dig,out/'native-opaque-back',w,h,groups=[(triangle(0.,0.,2.4,1.,True),[0.,0.,0.],[5.,2.,1.])])
        _,backs,bt,bp,_=compare_shot(k,back,plates[:1],m,RATE)
        assert backs[0]['independent']['black_opaque_backface_subsamples']>0
        assert backs[0]['independent']['visible_front_patch_subsamples']==0
        assert backs[0]['independent']['photo_lit_subsamples']>0
        report.update(opaque_backside=backs,opaque_backside_timeline=bt,opaque_backside_solution=bp)
        bad={}
        def reject(name,edit):
            q=copy.deepcopy(a);q['output_dir']=str(out/('refuse-'+name));edit(q)
            try:k.call(C,**q)
            except KimoError as e:assert not Path(q['output_dir']).exists();bad[name]=str(e).splitlines()[0]
            else:raise AssertionError(name+' unexpectedly accepted')
        reject('negative-rho',lambda q:q['radiosity_materials'][0].update(reflectance_rgb=[-.1,.2,.3]))
        reject('rho-over-contraction-profile',lambda q:q['radiosity_materials'][0].update(reflectance_rgb=[1.,.2,.3]))
        reject('negative-emission',lambda q:q['radiosity_materials'][0].update(emitted_radiance=[-1.,0.,0.]))
        reject('double-sided',lambda q:q['scene']['materials'][0].update(double_sided=True))
        reject('metallic',lambda q:q['scene']['materials'][0].update(metallic=.3))
        reject('unbound-reflectance',lambda q:q['scene']['materials'][0].update(albedo=[.1,.2,.3]))
        reject('direct-light',lambda q:q['scene']['lights'].append(dict(kind='directional',travel_direction=[0,0,1],radiance=[1,1,1])))
        reject('near-field-grid',lambda q:q['radiosity'].update(subdivisions=1))
        reject('unmet-contraction-error',lambda q:q['radiosity'].update(max_iterations=1,max_absolute_error=1e-12))
        reject('photo-near-field',lambda q:q['options']['receiver'].update(center=[0,0,3.5]))
        reject('unknown-baseline',lambda q:q['options'].update(photo_light_contract='infer_old_light'))
        reject('moving-geometry',lambda q:q['animation'].update(nodes=[dict(node=0,translation=dict(times=[0.],values=[[0,0,3]]))]))
        reject('unproved-shutter',lambda q:q.update(shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=2)))
        reject('duplicate-role',lambda q:q['radiosity_materials'][1].update(material=0))
        prior=(out/'native-radiosity'/'manifest.json').read_bytes()
        try:k.call(C,**a)
        except KimoError:pass
        else:raise AssertionError('prior output unexpectedly overwritten')
        assert prior==(out/'native-radiosity'/'manifest.json').read_bytes()
        report['refusals']=bad
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

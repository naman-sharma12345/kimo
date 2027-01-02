#!/usr/bin/env python3
"""Independent visible GGX normal quadrature and actual finite geometry
rough reflection oracle. Direct BRDF/PDF (not native cancelled ratio),
vectorized plane/barycentric ray intersections, complete native EXRs."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_sequence_reference import Kimo,KimoError,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_lens_reference import calibration,apply
from scene_registered_cutout_reference import matrix
from scene_registered_displacement_reference import camera_rays,unit
from scene_registered_radiosity_reference import rectangle,source_from_faces,ray_plane

D='inspect_scene3d_glossy_quadrature';C='render_scene3d_registered_glossy_sequence'
FIRST=101;RATE=(24000,1001)
CONTRACT='primary_photo_terminal_only_known_virtual_reflection'


def disk_lattice(count):
    nr,na={16:(2,8),64:(4,16),256:(8,32),1024:(16,64)}[count]
    r=np.sqrt((np.arange(nr)+.5)/nr)
    phase=np.where(np.arange(nr)%2==0,.5,1.)
    phi=(np.arange(na)[None]+phase[:,None])*math.tau/na
    return np.stack([r[:,None]*np.cos(phi),r[:,None]*np.sin(phi)],-1).reshape(-1,2)


def frame(n):
    n=unit(n);axis=np.eye(3)[np.argmin(abs(n),axis=-1)]
    u=unit(np.cross(axis,n));w=unit(np.cross(n,u))
    return n,u,w


def vndf(n,view,f0,roughness,count):
    """Independent vector half-normal sampler, then raw BRDF divided
    by explicit transformed VNDF PDF rather than cancelled Smith ratio."""
    n,u,w=frame(np.asarray(n,float));view=unit(view)
    nv=np.clip(np.sum(n*view,axis=-1),0.,1.);alpha=roughness**2;a2=alpha**2
    local=unit(np.stack([alpha*np.sum(u*view,axis=-1),alpha*np.sum(w*view,axis=-1),nv],-1))
    s=local[:,:2];sq=np.sum(s*s,axis=-1)
    t1=np.zeros_like(local);non=sq>0;t1[~non,0]=1.
    t1[non,0]=-s[non,1]/np.sqrt(sq[non]);t1[non,1]=s[non,0]/np.sqrt(sq[non])
    t2=np.cross(local,t1);disk=disk_lattice(count)
    x=disk[None,:,0];y=disk[None,:,1];mix=.5*(1+local[:,2,None])
    yp=(1-mix)*np.sqrt(np.maximum(0,1-x*x))+mix*y
    q=x[...,None]*t1[:,None]+yp[...,None]*t2[:,None]+np.sqrt(np.maximum(0,1-x*x-yp*yp))[...,None]*local[:,None]
    h=unit(q*np.array([alpha,alpha,1.]))
    h=unit(u[:,None]*h[...,0:1]+w[:,None]*h[...,1:2]+n[:,None]*h[...,2:3])
    vh=np.clip(np.sum(view[:,None]*h,axis=-1),0.,1.);nh=np.clip(np.sum(n[:,None]*h,axis=-1),0.,1.)
    l=unit(2*vh[...,None]*h-view[:,None]);nl=np.clip(np.sum(n[:,None]*l,axis=-1),0.,1.)
    accept=nl>0;rootv=np.sqrt(a2+(1-a2)*nv*nv);rootl=np.sqrt(a2+(1-a2)*nl*nl)
    Dggx=a2/(math.pi*(nh*nh*(a2-1)+1)**2)
    G1=2*nv/(nv+rootv)
    pdf=Dggx*G1[:,None]/(4*nv[:,None]) # actual outgoing direction PDF
    V=.5/(nl*rootv[:,None]+nv[:,None]*rootl)
    F=np.asarray(f0)[None,None]+(1-np.asarray(f0))[None,None]*(1-vh[...,None])**5
    weight=F*(Dggx*V*nl/pdf)[...,None]
    weight[~accept]=0.
    assert np.max(weight)<1+1e-12
    return h,l,weight,accept


def continuous(n,view,f0,r,nmu=160,nphi=512):
    # Independent deterministic outgoing-hemisphere integral, not VNDF.
    x,wg=np.polynomial.legendre.leggauss(nmu);mu=(x+1)/2;wg=wg/2
    ph=(np.arange(nphi)+.5)*math.tau/nphi
    u=np.sqrt(1-mu**2)
    local=np.stack(np.broadcast_arrays(u[:,None]*np.cos(ph),u[:,None]*np.sin(ph),mu[:,None]),-1).reshape(-1,3)
    n,ux,uy=frame(np.array(n));view=unit(view)
    d=local[:,0,None]*ux+local[:,1,None]*uy+local[:,2,None]*n
    h=unit(d+view);nh=np.clip(h@n,0,1);vh=np.clip(h@view,0,1);nv=float(n@view);nl=local[:,2]
    a2=r**4;dd=a2/(math.pi*(nh*nh*(a2-1)+1)**2)
    vis=.5/(nl*math.sqrt(a2+(1-a2)*nv*nv)+nv*np.sqrt(a2+(1-a2)*nl*nl))
    f=np.asarray(f0)+(1-np.asarray(f0))*(1-vh[:,None])**5
    out=np.sum(f*(dd*vis*nl*np.repeat(wg,nphi)*(math.tau/nphi))[:,None],axis=0)
    return out


def diagnostic(k):
    result=[]
    for n,v,f0,r in [([0,0,1],[0,0,1],[1.,1.,1.],1.),
        ([0,0,1],[.6,0,.8],[.8,.45,.2],.55),([0,0,1],[.97,0,.243],[.9,.5,1.],.75),
        ([0,0,1],[.999,0,.014],[.9,.5,.2],.12)]:
        nv=np.array([n],float);vv=np.array([v],float);cont=None if r==.12 else continuous(n,v,f0,r)
        entries=[]
        for count in (16,64,256,1024):
            h,l,weight,acc=vndf(nv,vv,np.array(f0),r,count)
            out=k.call(D,normal=n,view=v,f0_rgb=f0,roughness=r,samples=count)['quadrature']
            got=out['samples'];gh=np.array([q['half_vector'] for q in got]);gl=np.array([q['direction'] for q in got]);gw=np.array([q['weight_rgb'] for q in got])
            np.testing.assert_array_equal([q['accepted'] for q in got],acc[0])
            np.testing.assert_allclose(gh,h[0],atol=1e-12,rtol=0)
            np.testing.assert_allclose(gl,l[0],atol=1e-12,rtol=0)
            np.testing.assert_allclose(gw,weight[0],atol=2e-12,rtol=0)
            m=np.array(out['directional_single_scatter_albedo_rgb']);np.testing.assert_allclose(m,weight.mean(axis=1)[0],atol=2e-12,rtol=0)
            assert out['accepted']==int(acc.sum()) and out['below_hemisphere']==count-int(acc.sum())
            assert max(out['maximum_sample_weight_rgb'])<=1.
            entries.append(dict(samples=count,accepted=out['accepted'],below=out['below_hemisphere'],measured=m.tolist(),
                max_half_error=float(np.max(abs(gh-h[0]))),max_direction_error=float(np.max(abs(gl-l[0]))),
                max_direct_pdf_weight_error=float(np.max(abs(gw-weight[0]))),
                max_sample_weight=max(out['maximum_sample_weight_rgb']),
                continuous_max_error=None if cont is None else float(np.max(abs(m-cont)))))
        if r==1.:
            exact=1-math.log(2);assert abs(cont[0]-exact)<1e-12
            assert all(x['continuous_max_error']>y['continuous_max_error'] for x,y in zip(entries,entries[1:]))
            assert entries[-1]['continuous_max_error']<.001
        elif cont is not None:assert entries[-1]['continuous_max_error']<.02
        result.append(dict(normal=n,view=v,f0=f0,roughness=r,continuous=None if cont is None else cont.tolist(),lattice=entries))
    return result


def group(bounds,z,up,role,material=None,emission=None):
    return dict(faces=rectangle(*bounds,z,up),role=role,material=material,emission=emission)


def reflector(f0,roughness):
    return dict(mat(),albedo=list(f0),metallic=1.,roughness=roughness,double_sided=False)


def ordinary(albedo,metallic=0.,roughness=.55):
    return dict(mat(),albedo=list(albedo),metallic=metallic,roughness=roughness,double_sided=False)


def scene_from(groups,lights):
    scene=dict(sources=[],nodes=[],materials=[],lights=lights,
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    glossy=[];em=[]
    for i,q in enumerate(groups):
        scene['sources'].append(source_from_faces(q['faces']))
        scene['nodes'].append(dict(source=i,material=i,world=matrix(0,0,0)))
        if q['role']=='emission':
            scene['materials'].append(ordinary([0.,0.,0.],0.,1.));em.append(dict(material=i,radiance=q['emission']))
        else:
            scene['materials'].append(q['material'])
            if q['role']=='glossy':glossy.append(i)
    return scene,glossy,em


def controlled_groups():
    return [
        group((-.91,.88,-.65,.64),3.55,False,'glossy',reflector([.86,.57,.29],.44)),
        group((1.17,2.01,-.62,.57),1.17,True,'emission',emission=[6.,.45,.12]),
        group((-2.07,-1.14,-.57,.62),1.25,True,'ordinary',ordinary([.14,.54,.81])),
        group((1.34,1.67,-.22,.26),1.47,False,'ordinary',ordinary([0.,0.,0.])),
    ]


def art_groups(r):
    return [
        group((-1.35,1.35,-.83,.83),3.95,False,'glossy',reflector([.85,.88,.91],r)),
        group((.94,2.15,-.83,.82),1.02,True,'emission',emission=[8.,.48,.10]),
        group((-2.15,-.94,-.80,.86),1.05,True,'emission',emission=[.11,1.45,8.]),
    ]


def authored(src,digest,out,w,h,first=FIRST,rate=RATE,grid=2,calibrated=True,groups=None,samples=64,moving=True):
    use=controlled_groups() if groups is None else groups
    lights=[dict(kind='directional',travel_direction=[-.17,.11,-1.],radiance=[2.4,2.0,1.7])] if groups is None else []
    scene,glossy,em=scene_from(use,lights)
    a=dict(scene=scene,animation={},glossy_materials=glossy,emission_sources=em,
        glossy=dict(samples=samples,escape_radiance_rgb=[.025,.047,.075]),
        options=dict(receiver=dict(center=[0.,0.,6.5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[4.,3.]),
            photo_contract=CONTRACT,pixel_grid=grid),registration='per_frame_frozen_pinhole',
        shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    if moving:
        times=[(first-1)*rate[1]/rate[0],(first+3)*rate[1]/rate[0]]
        a['animation']['nodes']=[dict(node=1,translation=dict(times=times,values=[[.08,-.05,0.],[-.09,.045,0.]]))]
        a['shutter']=dict(open_offset=-1,close_offset=1,denominator=2,samples=2)
    return apply(a,calibration(w,h)) if calibrated else a


def geometry(a,time):
    nodes=a['scene']['nodes'];anim={q['node']:q for q in a['animation'].get('nodes',[])}
    triangles=[];materials=[]
    for i,q in enumerate(nodes):
        m=np.array(q['world'],float)
        if i in anim:
            rail=anim[i]['translation'];values=np.array(rail['values']);m=np.eye(4)
            m[:3,3]=[np.interp(time,rail['times'],values[:,j]) for j in range(3)]
        s=a['scene']['sources'][q['source']]['stream'];p=np.array([v['position'] for v in s['vertices']],'f4').astype(float)
        p=(p@m[:3,:3].T+m[:3,3]).astype('f4').astype(float)
        triangles.extend(p[np.asarray(s['indices'])]);materials.extend([q['material']]*len(s['indices']))
    tr=np.asarray(triangles);n=unit(np.cross(tr[:,1]-tr[:,0],tr[:,2]-tr[:,0]))
    return tr,n,np.array(materials)


def nearest(tris,o,d,near=.1,end=4e9,skip=None):
    best=np.broadcast_to(end,d.shape[:-1]).copy().astype(float);idx=np.full(len(d),-1,int)
    for i,tri in enumerate(tris):
        t,inside=ray_plane(tri,o,d);ok=inside&(t>=near)&(t<best)
        if skip is not None:ok&=skip!=i
        best=np.where(ok,t,best);idx=np.where(ok,i,idx)
    return best,idx


def brdf(material,n,l,v):
    nv=np.maximum(np.sum(n*v,axis=-1),0.);nl=np.maximum(np.sum(n*l,axis=-1),0.)
    h=unit(l+v);nh=np.clip(np.sum(n*h,axis=-1),0.,1.);vh=np.clip(np.sum(v*h,axis=-1),0.,1.)
    a2=material['roughness']**4;albedo=np.array(material['albedo']);metal=material['metallic']
    with np.errstate(divide='ignore',invalid='ignore'):
        Dggx=a2/(math.pi*(nh*nh*(a2-1)+1)**2)
        V=.5/(nl*np.sqrt(a2+(1-a2)*nv*nv)+nv*np.sqrt(a2+(1-a2)*nl*nl))
    f0=.04*(1-metal)+albedo*metal;F=f0+(1-f0)*(1-vh[:,None])**5
    return ((1-metal)*(1-F)*albedo/math.pi+F*(Dggx*V)[:,None])*nl[:,None]


def direct(a,tris,n,materials,ids,points,views):
    out=np.zeros_like(points);rays=blocks=0
    if not len(ids):return out,0,0
    for light in a['scene']['lights']:
        if light['kind']=='directional':
            d=np.broadcast_to(unit(-np.array(light['travel_direction'])),points.shape)
            ir=np.broadcast_to(light['radiance'],points.shape);end=np.full(len(ids),4e9)
        elif light['kind']=='point':
            delta=np.array(light['position'])-points;end=np.linalg.norm(delta,axis=-1);d=delta/end[:,None]
            ir=np.array(light['intensity'])/np.maximum(end,light['min_distance'])[:,None]**2
        else:raise AssertionError(light)
        eligible=(np.sum(n[ids]*d,axis=-1)>0)&(np.sum(n[ids]*views,axis=-1)>0)
        q=np.flatnonzero(eligible);rays+=len(q)
        _,h=nearest(tris,points[q],d[q],1e-9,end[q],skip=ids[q])
        visible=q[h<0];blocks+=int((h>=0).sum())
        for m in np.unique(materials[ids[visible]]):
            v=visible[materials[ids[visible]]==m]
            out[v]+=ir[v]*brdf(a['scene']['materials'][m],n[ids[v]],d[v],views[v])
    return out,rays,blocks


def tap(a,plate,t,counts):
    h,w=plate.shape[:2];dr=camera_rays(a,w,h);shape=dr.shape[:-1];d=dr.reshape(-1,3);o=np.zeros_like(d)
    tris,n,materials=geometry(a,t);depth,ids=nearest(tris,o,d)
    rec=a['options']['receiver'];z=rec['center'][2];p=d*z
    recv=(abs(p[:,0]-rec['center'][0])<=rec['half_size'][0])&(abs(p[:,1]-rec['center'][1])<=rec['half_size'][1])
    fg=(ids>=0)&(~recv|(depth<z));plane=recv&~fg
    front=fg.copy();front[fg]=np.sum(d[fg]*n[ids[fg]],axis=-1)<0
    RGB=np.broadcast_to(plate[:,:,None,None,:3],(*shape,3)).reshape(-1,3).astype(float).copy();RGB[fg]=0.
    emissions={q['material']:np.array(q['radiance']) for q in a['emission_sources']};glossy=set(a['glossy_materials'])
    front_ids=np.flatnonzero(front);matids=materials[ids[front_ids]]
    is_e=np.array([m in emissions for m in matids],bool);is_g=np.array([m in glossy for m in matids],bool)
    counts['primary_subsamples']+=len(d);counts['visible_front_subsamples']+=int(front.sum())
    counts['black_opaque_backface_subsamples']+=int((fg&~front).sum());counts['photo_terminal_subsamples']+=int(plane.sum())
    counts['outside_receiver_subsamples']+=int((~recv&~fg).sum());counts['visible_emission_subsamples']+=int(is_e.sum())
    counts['visible_glossy_subsamples']+=int(is_g.sum());counts['visible_ordinary_subsamples']+=int((~is_e&~is_g).sum())
    for j in np.flatnonzero(is_e):RGB[front_ids[j]]=emissions[matids[j]]
    points=d[front_ids]*depth[front_ids,None]
    non=np.flatnonzero(~is_e);q=front_ids[non]
    primary,rays,blocks=direct(a,tris,n,materials,ids[q],points[non],unit(-d[q]))
    RGB[q]=primary;counts['primary_direct_shadow_rays']+=rays;counts['primary_direct_blocked_rays']+=blocks
    # Bound independent memory: at most 64 primary points times requested
    # VNDF lattice, regardless of art raster size. No native hit used.
    num=a['glossy']['samples'];escape=np.array(a['glossy']['escape_radiance_rgb'])
    for m in glossy:
        chosen=np.flatnonzero(is_g&(matids==m))
        for b in range(0,len(chosen),64):
            q=chosen[b:b+64];idx=front_ids[q];tri=ids[idx];point=points[q];view=unit(-d[idx])
            material=a['scene']['materials'][m]
            hh,ll,ww,valid=vndf(n[tri],view,np.array(material['albedo']),material['roughness'],num)
            counts['vndf_sample_candidates']+=len(q)*num;counts['below_hemisphere']+=int((~valid).sum())
            counts['reflection_rays']+=int(valid.sum())
            counts['maximum_sample_weight_rgb']=np.maximum(counts['maximum_sample_weight_rgb'],ww.max(axis=(0,1)))
            counts['maximum_directional_single_scatter_albedo_rgb']=np.maximum(counts['maximum_directional_single_scatter_albedo_rgb'],ww.mean(axis=1).max(axis=0))
            ii,jj=np.nonzero(valid);ray=ll[ii,jj];org=point[ii];skip=tri[ii]
            dist,hit=nearest(tris,org,ray,1e-9,skip=skip)
            incoming=np.zeros((len(hit),3));miss=hit<0;incoming[miss]=escape
            counts['known_escape_misses']+=int(miss.sum());counts['opaque_geometry_hits']+=int((~miss).sum())
            found=np.flatnonzero(~miss);front2=found[(np.sum(n[hit[found]]*ray[found],axis=-1)<0)]
            counts['opaque_backface_blocks']+=len(found)-len(front2)
            sec_m=materials[hit[front2]];se=np.array([m in emissions for m in sec_m],bool)
            counts['reflected_emission_hits']+=int(se.sum());counts['reflected_ordinary_hits']+=int((~se).sum())
            counts['reflected_glossy_terminal_direct_hits']+=sum(m in glossy for m in sec_m[~se])
            for j in np.flatnonzero(se):incoming[front2[j]]=emissions[sec_m[j]]
            ordinary_idx=front2[~se]
            if len(ordinary_idx):
                v=ordinary_idx;secondary,rays,blocks=direct(a,tris,n,materials,hit[v],org[v]+ray[v]*dist[v,None],-ray[v])
                incoming[v]=secondary;counts['secondary_direct_shadow_rays']+=rays;counts['secondary_direct_blocked_rays']+=blocks
            contrib=np.zeros((len(q),num,3));contrib[ii,jj]=incoming*ww[ii,jj]
            RGB[idx]+=contrib.mean(axis=1)
    return RGB.reshape(*shape,3),fg.reshape(shape)


def times(a,f,rate):
    sh=a['shutter'];n=sh['samples'];den=2*n*sh['denominator']
    return [(f*den+2*n*sh['open_offset']+(2*j+1)*(sh['close_offset']-sh['open_offset']))*rate[1]/(den*rate[0]) for j in range(n)]


def photo_oracle(a,plate,f,rate):
    keys=['primary_subsamples','visible_front_subsamples','black_opaque_backface_subsamples','visible_emission_subsamples',
        'visible_ordinary_subsamples','visible_glossy_subsamples','photo_terminal_subsamples','outside_receiver_subsamples',
        'primary_direct_shadow_rays','primary_direct_blocked_rays','vndf_sample_candidates','below_hemisphere','reflection_rays',
        'known_escape_misses','opaque_geometry_hits','opaque_backface_blocks','reflected_emission_hits','reflected_ordinary_hits',
        'reflected_glossy_terminal_direct_hits','secondary_direct_shadow_rays','secondary_direct_blocked_rays']
    counts={k:0 for k in keys};counts['maximum_sample_weight_rgb']=np.zeros(3);counts['maximum_directional_single_scatter_albedo_rgb']=np.zeros(3)
    total=None;masks=[]
    for t in times(a,f,rate):
        rgb,mask=tap(a,plate,t,counts)
        reduced=rgb.sum(axis=(2,3));total=reduced if total is None else total+reduced
        masks.append(np.any(mask,axis=(2,3)))
    n=a['shutter']['samples']*a['options']['pixel_grid']**2
    picture=np.concatenate([(total/n).astype('f4'),plate[...,3:4]],axis=-1)
    touched=np.any(masks,axis=0);picture[~touched]=plate[~touched]
    counts['maximum_sample_weight_rgb']=counts['maximum_sample_weight_rgb'].tolist()
    counts['maximum_directional_single_scatter_albedo_rgb']=counts['maximum_directional_single_scatter_albedo_rgb'].tolist()
    counts['exact_outside_pixels']=int((~touched).sum())
    return picture,counts,touched


def compare_shot(k,a,plates,manifest,rate):
    r=k.call(C,**a);dest=Path(a['output_dir'])
    pics,replay=verify_package(k,r,dest,plates,manifest,first=manifest['first_frame'],rate=rate)
    metrics=[]
    for i,(p,photo) in enumerate(zip(pics,plates)):
        f=manifest['first_frame']+i;expected,counts,mask=photo_oracle(a,photo,f,rate)
        err=float(np.max(abs(p.astype(float)-expected)));assert err<3e-6,err
        np.testing.assert_array_equal(p[~mask].view('u4'),photo[~mask].view('u4'))
        st=r['frame_stats'][i]['stats'];g=st['glossy']
        for key,v in counts.items():
            if key=='exact_outside_pixels':continue
            target=st[key] if key in st else g[key]
            if isinstance(v,list):np.testing.assert_allclose(target,v,atol=2e-12,rtol=0)
            else:assert target==v,(key,target,v,f)
        metrics.append(dict(frame=f,max_abs_rgb=err,exact_words=int((p.view('u4')==expected.view('u4')).sum()),total_words=p.size,independent=counts,native=st))
    return pics,metrics,replay


def plate_values(w,h):
    y,x=np.mgrid[:h,:w];out=[]
    for i in range(3):
        p=np.stack([.20+.008*x+.012*i,.13+.009*y,.22+.018*((x+2*y)%7),np.ones_like(x)],-1).astype('f4')
        p[0,0,2]=-0.;out.append(p)
    return out


def run(exe,out):
    out.mkdir(parents=True,exist_ok=False);report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=300.) as k:
        report['angular_diagnostics']=diagnostic(k)
        w,h=48,28;plates=plate_values(w,h);src=out/'reviewed-photo';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
        a=authored(src,digest,out/'native-glossy',w,h)
        pics,rec,replay=compare_shot(k,a,plates,manifest,RATE)
        assert sum(q['independent']['reflected_emission_hits'] for q in rec)>0
        assert sum(q['independent']['reflected_ordinary_hits'] for q in rec)>0
        assert sum(q['independent']['opaque_backface_blocks'] for q in rec)>0
        assert sum(q['independent']['secondary_direct_shadow_rays'] for q in rec)>0
        clean=copy.deepcopy(a);clean['output_dir']=str(out/'native-no-black-back-blocker')
        clean['scene']['nodes']=clean['scene']['nodes'][:-1]
        pc,rc,tc=compare_shot(k,clean,plates,manifest,RATE)
        assert sum(q['independent']['opaque_backface_blocks'] for q in rc)==0
        assert any(np.any(x.view('u4')!=y.view('u4')) for x,y in zip(pics,pc))
        report.update(registered=rec,timeline=replay,blocker_removed=rc,blocker_removed_timeline=tc)
        # Turn the actual reflected ordinary panel into another rough
        # metallic material. It must terminate with direct GGX only,
        # not recurse through a second glossy sample lattice.
        terminal=copy.deepcopy(a);terminal['output_dir']=str(out/'native-glossy-secondary-direct-only')
        terminal['scene']['materials'][2]['metallic']=1.;terminal['glossy_materials'].append(2)
        _,tr,tt=compare_shot(k,terminal,plates,manifest,RATE)
        assert all(q['independent']['reflected_glossy_terminal_direct_hits']>0 and
            q['independent']['reflected_glossy_terminal_direct_hits']==q['independent']['reflected_ordinary_hits'] for q in tr)
        report.update(glossy_secondary_direct_only=tr,glossy_secondary_direct_only_timeline=tt)
        # Exact center normal-incidence, white F0 roughness=1 against known
        # white reflection escape, no other geometry or direct irradiance.
        w,h=41,25;pw=plate_values(w,h)[:1];src2=out/'analytic-source';m2,d2=write_sequence(src2,pw,first=0,rate=RATE)
        white=authored(src2,d2,out/'native-white-escape',w,h,first=0,rate=RATE,grid=1,calibrated=False,
            groups=[group((-.8,.8,-.65,.65),3.4,False,'glossy',reflector([1.,1.,1.],1.))],samples=1024,moving=False)
        white['glossy']['escape_radiance_rgb']=[1.,1.,1.]
        wp,wr,wt=compare_shot(k,white,pw,m2,RATE)
        center=wp[0][h//2,w//2,:3];analytic=1-math.log(2.)
        assert np.max(abs(center-analytic))<.001
        report.update(native_white_center=dict(actual=center.tolist(),analytic=analytic,max_error=float(np.max(abs(center-analytic))),record=wr[0]),native_white_timeline=wt)
        bad={}
        def reject(name,edit):
            q=copy.deepcopy(a);q['output_dir']=str(out/('refuse-'+name));edit(q)
            try:k.call(C,**q)
            except KimoError as e:assert not Path(q['output_dir']).exists();bad[name]=str(e).splitlines()[0]
            else:raise AssertionError(name+' unexpectedly accepted')
        reject('nonmetallic-reflector',lambda q:q['scene']['materials'][0].update(metallic=.5))
        reject('near-delta-roughness',lambda q:q['scene']['materials'][0].update(roughness=.01))
        reject('double-sided',lambda q:q['scene']['materials'][0].update(double_sided=True))
        reject('negative-escape',lambda q:q['glossy'].update(escape_radiance_rgb=[-1.,0.,0.]))
        reject('negative-emission',lambda q:q['emission_sources'][0].update(radiance=[-1.,0.,0.]))
        reject('duplicate-reflector',lambda q:q['glossy_materials'].append(0))
        reject('conflicting-emission',lambda q:q['emission_sources'][0].update(material=0))
        reject('unknown-photo-reference',lambda q:q['options'].update(photo_contract='sample_original_photo'))
        reject('unknown-recursion',lambda q:q['glossy'].update(bounces=2))
        reject('unresolved-sampling',lambda q:q['glossy'].update(samples=32))
        reject('behind-photo-terminal',lambda q:q['scene']['nodes'][0]['world'][2].__setitem__(3,5.))
        prior=(out/'native-glossy'/'manifest.json').read_bytes()
        try:k.call(C,**a)
        except KimoError:pass
        else:raise AssertionError('previous verified destination overwritten')
        assert prior==(out/'native-glossy'/'manifest.json').read_bytes()
        report['refusals']=bad
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

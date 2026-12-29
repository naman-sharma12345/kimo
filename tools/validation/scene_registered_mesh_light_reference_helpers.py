"""World rectangular patch and independent triangle quadrature oracle."""
import copy,math
from pathlib import Path
import numpy as np
from scene_registered_sequence_reference import Kimo,KimoError,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_lens_reference import calibration,apply,inverse
from scene_registered_cutout_reference import matrix
from scene_mesh_emitter_reference import quad

C='render_scene3d_registered_mesh_light_sequence';FIRST=17;RATE=(25,1)
CONTRACT='additive_virtual_mesh_only_preserve_original_baseline'
RHO=np.array([.42,.61,.28]);PHOTO_Z=5.2
COLOR=np.array([.24,.47,.67]);METAL=.31;ROUGH=.53
DIR=np.array([.43,-.19,1.]);RAD=np.array([2.2,1.3,1.7])
# bounds x0,x1,y0,y1,z; geometric normal sign; kind; material.
PATCHES=[
    ((.83,1.31,-.43,-.07,2.08),1,'emitter',0),
    ((-1.37,-1.04,.18,.56,2.27),1,'emitter',1),
    ((-.43,-.13,-.39,-.10,1.65),-1,'emitter',1),
    ((.12,.51,.36,.77,3.15),-1,'cg',2),
    ((.36,.65,-.31,.26,2.97),-1,'holdout',3),
    ((-.31,.07,.11,.36,1.38),-1,'holdout',3),
]
EMISSION={0:np.array([11.,5.,2.]),1:np.array([2.5,6.,10.])}


def unit(v):
    v=np.asarray(v,float);return v/np.maximum(np.linalg.norm(v,axis=-1,keepdims=True),1e-30)


def patch_values(params):
    return tuple(float(np.float32(x)) for x in params)


def source_patch(p,sign):
    x0,x1,y0,y1,z=p
    return quad(x0,x1,y0,y1,z,up=sign>0)


def material_list():
    return [dict(mat(),albedo=[0.]*3,double_sided=False),
            dict(mat(),albedo=[0.]*3,double_sided=False),
            dict(mat(),albedo=COLOR.tolist(),metallic=METAL,roughness=ROUGH,double_sided=True),
            dict(mat(),albedo=[0.]*3,double_sided=True)]


def authored(src,digest,out,w,h,patches=PATCHES,n=8,grid=2,calibrated=True,light=True,samples=1):
    scene=dict(sources=[source_patch(p,s) for p,s,_,_ in patches],
        nodes=[dict(source=i,material=m,world=matrix(0,0,0)) for i,(_,_,_,m) in enumerate(patches)],
        materials=material_list(),lights=[dict(kind='directional',travel_direction=DIR.tolist(),radiance=RAD.tolist())] if light else [],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    emitter_materials=sorted({m for _,_,role,m in patches if role=='emitter'})
    opts=dict(receiver=dict(center=[0.,0.,PHOTO_Z],normal=[0,0,-1],u_axis=[1,0,0],half_size=[2.25,1.75]),
        reflectance_rgb=RHO.tolist(),photo_light_contract=CONTRACT,pixel_grid=grid,
        real_holdout_nodes=[i for i,(_,_,role,_) in enumerate(patches) if role=='holdout'])
    a=dict(scene=scene,animation={},mesh_emitters=[dict(material=m,radiance=EMISSION[m].tolist(),subdivisions=n) for m in emitter_materials],
        options=opts,registration='per_frame_frozen_pinhole',shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=samples) if samples>1 else dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    return apply(a,calibration(w,h)) if calibrated else a


def geometry_at(a,patches,translations=None):
    """Independently round actual stream vertex positions and rigid translation
    once to native F32. This fixture admits only fixed/translated axis rectangles."""
    out=[]
    if translations is None:translations={}
    for i,(p,s,role,m) in enumerate(patches):
        q=np.array(patch_values(p),float);t=np.array(translations.get(i,[0.,0.,0.]))
        q=(q+t[[0,0,1,1,2]]).astype('f4').astype(float)
        out.append((q,s,role,m))
    return out


def lattice(a,w,h):
    g=a['options']['pixel_grid'];y,x,sy,sx=np.indices((h,w,g,g))
    p=np.stack([x+(sx+.5)/g,y+(sy+.5)/g],-1)
    if a.get('calibrated_lens'):
        l=a['calibrated_lens'];xy=(inverse(l,p)-[l['cx_px'],l['cy_px']])/l['focal_px']
    else:xy=(p-[w/2,h/2])/h
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1)


def hit(p,o,d):
    x0,x1,y0,y1,z=p
    with np.errstate(divide='ignore',invalid='ignore'):
        t=(z-o[...,2])/d[...,2];xy=o[...,:2]+d[...,:2]*t[...,None]
    return t,(d[...,2]!=0)&(xy[...,0]>=x0)&(xy[...,0]<=x1)&(xy[...,1]>=y0)&(xy[...,1]<=y1)


def blocked(shapes,point,dir,end,skip=(),infinite=False):
    result=np.zeros(dir.shape[:-1],bool)
    for i,(p,_,_,_) in enumerate(shapes):
        if i in skip:continue
        t,inside=hit(p,point,dir)
        result|=inside&(t>1e-9)&(t<=(4e9 if infinite else end))
    return result


def sample_positions(p,sign,n):
    """Compute the centroid of each independently enumerated triangular cell
    in two exact rectangle triangles. No point-light approximation."""
    x0,x1,y0,y1,z=p
    corners=np.array([[x0,y0,z],[x1,y0,z],[x1,y1,z],[x0,y1,z]])
    faces=([0,1,2],[0,2,3]) if sign>0 else ([0,2,1],[0,3,2])
    values=[]
    for f in faces:
        a,b,c=corners[list(f)]
        # Construct small triangle vertices as exact integer lattice points;
        # compute centroid of each explicitly, independent of native formulas.
        def pt(i,j):return a+(i*(b-a)+j*(c-a))/n
        for i in range(n):
            for j in range(n-i):
                values.append((pt(i,j)+pt(i+1,j)+pt(i,j+1))/3)
                if i+j+1<n:values.append((pt(i+1,j)+pt(i+1,j+1)+pt(i,j+1))/3)
    return np.array(values),((x1-x0)*(y1-y0))/(2*n*n)


def emitters(a,shapes):
    desc={d['material']:d for d in a['mesh_emitters']};out=[]
    for i,(p,s,r,m) in enumerate(shapes):
        if r!='emitter':continue
        d=desc[m];rad=np.array(d['radiance'])
        if np.all(rad==0.):continue
        positions,weight=sample_positions(p,s,d['subdivisions'])
        out.append((i,positions,weight,np.array([0.,0.,s]),rad))
    return out


def ggx(l,v,n):
    # Vectorized independent glTF GGX BRDF. V and L unit directions
    # from actual surface toward camera and light, respectively.
    nl=np.maximum(0.,np.sum(l*n,axis=-1));nv=np.maximum(0.,np.sum(v*n,axis=-1))
    h=unit(l+v);nh=np.maximum(0.,np.sum(h*n,axis=-1));vh=np.clip(np.sum(v*h,axis=-1),0,1)
    a2=ROUGH**4;f0=.04*(1-METAL)+COLOR*METAL
    F=f0+(1-f0)*(1-vh[...,None])**5
    D=a2/(math.pi*(1+nh*nh*(a2-1))**2)
    den=nl*np.sqrt(nv*nv*(1-a2)+a2)+nv*np.sqrt(nl*nl*(1-a2)+a2)
    vis=np.divide(.5,den,out=np.zeros_like(den),where=den>0)
    f=(1-METAL)*(1-F)*COLOR/math.pi+F*(D*vis)[...,None]
    return np.where(((nl>0)&(nv>0))[...,None],f,0.)


def finite_integral(points,normal,shapes,emit,receiver_id=None,view=None,infinite=False):
    accum=np.zeros_like(points);rays=blocks=0
    n=np.broadcast_to(normal,points.shape)
    for e,positions,weight,en,rad in emit:
        delta=positions[None,:,:]-points[:,None,:];dist=np.linalg.norm(delta,axis=-1);d=unit(delta)
        le=np.maximum(0.,-d@en);nl=np.maximum(0.,np.sum(d*n[:,None,:],axis=-1))
        valid=(le>0)&(nl>0);rays+=int(valid.sum())
        b=blocked(shapes,points[:,None,:],d,dist,skip=(e,receiver_id),infinite=infinite)
        blocks+=int((valid&b).sum())
        strength=np.where(valid&~b,weight*le*nl/np.maximum(dist*dist,1e-30),0.)
        if view is None:
            accum+=np.sum(strength,axis=-1)[:,None]*rad
        else:
            f=ggx(d,view[:,None,:],n[:,None,:]);accum+=np.sum(f*strength[...,None],axis=1)*rad
    return accum,rays,blocks


def baseline_cg(a,points,view,shapes,receiver_id):
    rgb=np.zeros_like(points);rays=blocks=0;n=np.array([0,0,-1.])
    for light in a['scene']['lights']:
        assert light['kind']=='directional'
        ld=unit(-np.array(light['travel_direction']));d=np.broadcast_to(ld,points.shape);nl=max(0.,float(n@ld))
        if nl==0:continue
        b=blocked(shapes,points,d,np.full(len(points),4e9),skip=(receiver_id,))
        rays+=len(points);blocks+=int(b.sum())
        rgb+=np.where(b[:,None],0.,ggx(d,view,n)*np.array(light['radiance'])*nl)
    return rgb,rays,blocks


def sample_oracle(a,plate,patches=PATCHES,translations=None,infinite=False):
    h,w=plate.shape[:2];r=lattice(a,w,h);g=a['options']['pixel_grid'];d=r.reshape(-1,3)
    orig=np.broadcast_to(plate[:,:,:3,None,None],(h,w,3,g,g)).transpose(0,1,3,4,2).reshape(-1,3).astype(float)
    out=orig.copy();changed=np.zeros_like(orig,dtype=bool)
    shapes=geometry_at(a,patches,translations);em=emitters(a,shapes)
    rec=a['options']['receiver'];pz=rec['center'][2];p=d*pz
    plane=(abs(p[:,0]-rec['center'][0])<=rec['half_size'][0])&(abs(p[:,1]-rec['center'][1])<=rec['half_size'][1])
    real=np.full(len(d),4e9);vir=np.full(len(d),4e9);vid=np.full(len(d),-1,int)
    for i,(q,sign,role,m) in enumerate(shapes):
        z,hitmask=hit(q,np.zeros_like(d),d);ok=hitmask&(z>=.1)
        if role=='holdout':real=np.where(ok&(z<real),z,real)
        else:
            take=ok&(z<vir);vir=np.where(take,z,vir);vid=np.where(take,i,vid)
    plane_depth=np.where(plane,pz,4e9)
    virtual=(vid>=0)&(vir<real)&(vir<plane_depth)
    holdout=(real<4e9)&(real<=plane_depth)&~virtual
    receiver=plane&~virtual&~holdout
    photo_rays=photo_blocks=cg_rays=cg_blocks=mesh_cg_rays=mesh_cg_blocks=0
    visemit=blackemit=ordinary=lit=0
    idx=np.flatnonzero(receiver);rho=np.array(a['options']['reflectance_rgb'])
    if len(idx) and np.any(rho!=0.):
        ir,photo_rays,photo_blocks=finite_integral(p[idx],np.array([0,0,-1.]),shapes,em,infinite=infinite)
        addition=ir*rho/math.pi;out[idx]+=addition;changed[idx]=addition!=0.
        lit=int(np.any(addition!=0.,axis=-1).sum())
    for i,(q,s,role,m) in enumerate(shapes):
        ii=np.flatnonzero(virtual&(vid==i))
        if not len(ii):continue
        changed[ii]=True
        if role=='emitter':
            rad=np.array(next(e['radiance'] for e in a['mesh_emitters'] if e['material']==m))
            if s<0:out[ii]=rad;visemit+=len(ii)
            else:out[ii]=0.;blackemit+=len(ii)
        else:
            assert role=='cg';ordinary+=len(ii);point=d[ii]*vir[ii,None];view=unit(-d[ii])
            rgb,mesh_cg,blocked_cg=finite_integral(point,np.array([0,0,-1.]),shapes,em,receiver_id=i,view=view,infinite=infinite)
            lit_base,rr,bb=baseline_cg(a,point,view,shapes,i);out[ii]=rgb+lit_base
            mesh_cg_rays+=mesh_cg;mesh_cg_blocks+=blocked_cg;cg_rays+=mesh_cg+rr;cg_blocks+=blocked_cg+bb
    st=dict(primary_subsamples=len(d),ordinary_cg_subsamples=ordinary,visible_mesh_emitter_subsamples=visemit,black_opaque_emitter_backface_subsamples=blackemit,
        real_holdout_subsamples=int(holdout.sum()),photo_receiver_subsamples=int(receiver.sum()),outside_receiver_subsamples=int((~virtual&~holdout&~receiver).sum()),
        photo_lit_subsamples=lit,photo_shadow_rays=photo_rays,photo_blocked_rays=photo_blocks,cg_direct_shadow_rays=cg_rays,cg_direct_blocked_rays=cg_blocks,
        cg_mesh_shadow_rays=mesh_cg_rays,cg_mesh_blocked_rays=mesh_cg_blocks)
    return out.reshape(h,w,g,g,3).sum(axis=(2,3)),changed.reshape(h,w,g,g,3).any(axis=(2,3)),st


def oracle(a,plate,patches=PATCHES,translations=None,infinite=False):
    taps=[None] if translations is None else translations
    rgb=np.zeros_like(plate[...,:3],float);change=np.zeros_like(rgb,bool);stats={}
    for t in taps:
        v,c,st=sample_oracle(a,plate,patches,t,infinite)
        rgb+=v;change|=c
        for name,x in st.items():stats[name]=stats.get(name,0)+x
    p=plate.copy();resolved=(rgb/(len(taps)*a['options']['pixel_grid']**2)).astype('f4')
    p[...,:3]=np.where(change,resolved,plate[...,:3])
    return p,change,stats


def verify_frames(a,pics,plates,result,patches=PATCHES,motions=None):
    rows=[]
    for i,(actual,plate) in enumerate(zip(pics,plates)):
        expected,change,stats=oracle(a,plate,patches,None if motions is None else motions[i])
        np.testing.assert_allclose(actual,expected,rtol=0,atol=3e-6)
        native=result['frame_stats'][i]['stats']
        for key,v in stats.items():
            got=native['photo_mesh']['shadow_rays' if key=='photo_shadow_rays' else 'blocked_rays'] if key.startswith('photo_') and key in ('photo_shadow_rays','photo_blocked_rays') else native[key]
            assert got==v,(key,got,v)
        # Independent exact active triangle/sample count, whole actual
        # geometry front certificate and native ray accounting. In these
        # opposed parallel fixtures each front photo source sample has
        # positive receiver cosine, including the blocked samples.
        desc={e['material']:e for e in a['mesh_emitters']};taps=a['shutter']['samples']
        active=[desc[m] for _,_,role,m in patches if role=='emitter' and any(desc[m]['radiance'])]
        assert native['active_emitter_triangle_tap_sum']==2*len(active)*taps
        assert native['active_emitter_sample_tap_sum']==sum(2*d['subdivisions']**2 for d in active)*taps
        if 'certified_front_geometry_triangle_tap_sum' in native:
            assert native['certified_front_geometry_triangle_tap_sum']==2*len(patches)*taps
        assert native['photo_mesh']['groups_tested']==(native['photo_receiver_subsamples']*2*len(active) if any(a['options']['reflectance_rgb']) else 0)
        assert native['photo_mesh']['sample_candidates']==native['photo_mesh']['shadow_rays']
        assert native['actual_native_rays']==native['actual_primary_geometry_queries']+native['plane_queries']+native['cg_direct_shadow_rays']+native['photo_mesh']['shadow_rays']
        outside=~change.any(-1);np.testing.assert_array_equal(actual[outside].view('u4'),plate[outside].view('u4'))
        assert int(native['unchanged_original_pixels'])==int(np.all(actual.view('u4')==plate.view('u4'),axis=-1).sum())
        rows.append(dict(max_abs=float(np.max(abs(actual.astype(float)-expected))),exact_words=int((actual.view('u4')==expected.view('u4')).sum()),
            total_words=actual.size,exact_exterior_pixels=int(outside.sum()),native=native,independent=stats))
    return rows


def plate_values(f,w,h):
    y,x=np.mgrid[:h,:w]
    p=np.stack([.16+.006*x+.025*(f-FIRST),.22+.007*y,.23+.015*((x+2*y)%9),np.ones_like(x)],-1).astype('f4')
    p[0,0,:3]=[-0.,np.finfo('f4').tiny,11.]
    return p

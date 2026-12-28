#!/usr/bin/env python3
"""Independent sorted-plane voxel optical integrals, explicit finite
occlusion and per-channel single-scattering source quadrature. No native
DDA/intersection/shading code participates in expected values."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR as exr
from numpy.polynomial.legendre import leggauss
from scene_registered_lens_reference import calibration,apply,inverse
from scene_registered_probe_reference import probe_file,directions,map_values
from scene_registered_sequence_reference import Kimo,KimoError,FIRST,N,D,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_cutout_reference import matrix

C='render_scene3d_registered_volume_sequence'
PHOTO_Z=6.
DIRECTION=np.array([-.26,-.13,1.]);DIRECTION/=np.linalg.norm(DIRECTION)
RAD=np.array([3.6,2.8,2.2])
POINT=np.array([1.3,-.28,2.65]);INT=np.array([2.3,4.6,6.2])
COLOR=np.array([.45,.32,.17]);METAL=.21;ROUGH=.54
# x0,x1,y0,y1,z; authored real blocker, real foreground holdout,
# and ordinary virtual untextured CGI inside volume.
PATCHES=[tuple(float(np.float32(v)) for v in p) for p in [(-.34,.22,-.25,.35,4.2),(-.78,-.44,-.24,.4,1.6),(.18,.75,-.58,.23,3.15),(1.45,3.5,-1.8,1.8,1.6)]]


def volume(lo,hi,dims,density,ext,albedo,emission,g=0.,q=4):
    return dict(bounds_min=list(lo),bounds_max=list(hi),dimensions=list(dims),density=np.asarray(density,dtype='f4').reshape(-1).tolist(),
        extinction_per_density_unit=list(ext),scattering_albedo_rgb=list(albedo),emission_per_density_unit=list(emission),phase_g=g,quadrature_samples=q)


def homogeneous():
    return volume([-.8,-.8,2.], [.8,.8,3.], [1,1,1], [1.2], [.7,.37,.2], [.45,.7,.24], [.05,.025,.015], .4, 4)


def heterogeneous(scatter=True):
    z,y,x=np.indices((5,4,4))
    density=((x*7+y*5+z*3)%12)/10.;density[(x+y+z)%7==0]=0.
    return volume([-.91,-.72,2.12],[.83,.67,3.82],[4,4,5],density,
        [.52,.91,.24],[.62,.48,.75] if scatter else [0,0,0],[.035,.013,.023],.32,8)


def plate_values(frame,w,h):
    y,x=np.mgrid[:h,:w]
    p=np.stack([.27+.035*x+((x+y)%4)*.07,.18+.051*y,.3+.035*((x*3+y*5+frame)%13),np.ones_like(x)],-1).astype('f4')
    p[0,0,:3]=[-0.,np.finfo('f4').tiny,11.]
    return p


def patch_stream(patch):
    x0,x1,y0,y1,z=patch
    return dict(kind='stream',stream=dict(vertices=[dict(position=[x,y,z],normal=[0,0,-1],uv=[u,v],tangent=[1,0,0,-1])
        for x,y,u,v in [(x0,y0,0,0),(x1,y0,1,0),(x1,y1,1,1),(x0,y1,0,1)]],indices=[[0,2,1],[0,3,2]]))


def authored(src,digest,out,w,h,vol,geometry=False,lighting='none',grid=1,samples=1,rate=(N,D),calibrated=False):
    scene=dict(sources=[],nodes=[],materials=[],lights=[],camera=dict(eye=[0,0,0],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    if geometry:
        scene['sources']=[patch_stream(p) for p in PATCHES]
        scene['nodes']=[dict(source=i,material=1 if i==2 else 0,world=matrix(0,0,0)) for i in range(len(PATCHES))]
        scene['materials']=[dict(mat(),albedo=[0]*3,double_sided=True),dict(mat(),albedo=COLOR.tolist(),metallic=METAL,roughness=ROUGH,double_sided=True)]
    if lighting=='front' or lighting=='back':
        scene['lights']=[dict(kind='directional',travel_direction=[0,0,1. if lighting=='front' else -1.],radiance=RAD.tolist())]
    elif lighting=='mixed':
        scene['lights']=[dict(kind='directional',travel_direction=(-DIRECTION).tolist(),radiance=RAD.tolist()),
                         dict(kind='point',position=POINT.tolist(),intensity=INT.tolist(),min_distance=.1)]
    opts=dict(receiver=dict(center=[0.,0.,PHOTO_Z],normal=[0,0,-1],u_axis=[1,0,0],half_size=[5.,4.]),
              pixel_grid=grid,photo_terminal_contract='visible_frozen_radiance_terminal',real_holdout_nodes=[0,1,3] if geometry else [])
    shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=samples) if samples>1 else dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    a=dict(scene=scene,animation={},options=opts,volume=vol,registration='per_frame_frozen_pinhole',shutter=shutter,
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out))
    return apply(a,calibration(w,h)) if calibrated else a


def unit(d):return d/np.maximum(np.linalg.norm(d,axis=-1,keepdims=True),1e-30)


class OracleGrid:
    def __init__(self,vol):
        self.lo=np.array(vol['bounds_min']);self.hi=np.array(vol['bounds_max']);self.dims=np.array(vol['dimensions'])
        self.planes=[np.linspace(self.lo[j],self.hi[j],self.dims[j]+1) for j in range(3)]
        self.rho=np.array(vol['density'],dtype='f4').reshape(tuple(self.dims[::-1])).astype(float)
        self.ext=np.array(vol['extinction_per_density_unit']);self.albedo=np.array(vol['scattering_albedo_rgb'])
        self.emission=np.array(vol['emission_per_density_unit']);self.g=vol['phase_g']
    def partition(self,o,d,start,end):
        """Independent intersect every grid plane, sort, then classify
        strict interior segment midpoint. Vectorized over light queries."""
        o,d=np.broadcast_arrays(np.atleast_2d(o),np.atleast_2d(d))
        n=len(o);near=np.broadcast_to(start,(n,)).astype(float).copy();far=np.broadcast_to(end,(n,)).astype(float).copy()
        parallel=d==0.
        valid=np.all(~parallel|((o>=self.lo)&(o<self.hi)),axis=1)
        with np.errstate(divide='ignore',invalid='ignore'):
            t1=(self.lo-o)/d;t2=(self.hi-o)/d
        near=np.maximum(near,np.where(parallel,-np.inf,np.minimum(t1,t2)).max(1))
        far=np.minimum(far,np.where(parallel,np.inf,np.maximum(t1,t2)).min(1))
        valid&=far>near;near=np.where(valid,near,0.);far=np.where(valid,far,0.)
        all_t=[near,far]
        for j,p in enumerate(self.planes):
            for value in p[1:-1]:
                with np.errstate(divide='ignore',invalid='ignore'):t=(value-o[:,j])/d[:,j]
                all_t.append(np.where((t>near)&(t<far)&~parallel[:,j],t,far))
        t=np.sort(np.stack(all_t,-1),axis=1)
        left,right=t[:,:-1],t[:,1:];length=right-left
        midpoint=o[:,None,:]+d[:,None,:]*((left+right)/2)[...,None]
        idx=np.floor((midpoint-self.lo)/(self.hi-self.lo)*self.dims).astype(int)
        idx=np.clip(idx,0,self.dims-1)
        rho=self.rho[idx[...,2],idx[...,1],idx[...,0]]
        rho=np.where((length>0)&valid[:,None],rho,0.)
        return left,right,rho
    def trans(self,o,d,start,end):
        a,b,r=self.partition(o,d,start,end)
        depth=np.sum((b-a)*r,axis=1)
        return np.exp(-depth[:,None]*self.ext)


def patch_hit(p,o,d):
    x0,x1,y0,y1,z=p
    with np.errstate(divide='ignore',invalid='ignore'):
        t=(z-o[...,2])/d[...,2];q=o+d*t[...,None]
    ok=(q[...,0]>=x0)&(q[...,0]<=x1)&(q[...,1]>=y0)&(q[...,1]<=y1)&np.isfinite(t)
    return t,ok


def blockers(shapes,o,d,end,skip=-1):
    hit=np.zeros(len(o),bool)
    for i,p in enumerate(shapes):
        if i==skip:continue
        t,ok=patch_hit(p,o,d);hit|=ok&(t>1e-9)&(t<=end)
    return hit


def source_lights(a,points,probe=(),wrong_infinite_point=False):
    for light in a['scene']['lights']:
        if light['kind']=='directional':
            d=unit(-np.array(light['travel_direction']))
            yield np.broadcast_to(d,points.shape),np.broadcast_to(light['radiance'],points.shape),np.full(len(points),4e9)
        else:
            d=np.array(light['position'])-points;dist=np.linalg.norm(d,axis=-1)
            yield unit(d),np.array(light['intensity'])/np.maximum(dist[:,None],light['min_distance'])**2,np.full(len(points),4e9) if wrong_infinite_point else dist

    for area in a['options'].get('area_lights',[]):
        n=unit(np.array(area['normal']));u=unit(np.array(area['u_axis']));v=np.cross(n,u)
        half=np.array(area['half_size']);g=area['samples_per_axis']
        cell=4*half[0]*half[1]/g**2
        for y in range(g):
            for x in range(g):
                pos=np.array(area['center'])+((2*(x+.5)/g-1)*half[0])*u+((2*(y+.5)/g-1)*half[1])*v
                delta=pos-points;dist=np.linalg.norm(delta,axis=-1);d=unit(delta)
                cosine=np.maximum(0.,-d@n)
                yield d,np.array(area['radiance'])*cell*cosine[:,None]/dist[:,None]**2,dist
    for d,e in probe:
        yield np.broadcast_to(d,points.shape),np.broadcast_to(e,points.shape),np.full(len(points),4e9)


def scatter_source(a,grid,points,camera_dir,channel,shapes,probe=(),wrong_infinite_point=False):
    out=np.zeros(len(points))
    for d,e,end in source_lights(a,points,probe,wrong_infinite_point):
        t=grid.trans(points,d,0.,end);vis=~blockers(shapes,points,d,end)
        cos=np.clip(d@camera_dir,-1,1)
        phase=(1-grid.g**2)/(4*math.pi*(1+grid.g**2-2*grid.g*cos)**1.5)
        out+=np.where(vis,e[:,channel]*t[:,channel]*phase,0.)
    return out


def surface_rgb(a,grid,p,view,shapes,probe=(),wrong_infinite_point=False):
    n=np.array([0,0,-1.])
    rgb=np.zeros(3)
    for dd,ee,end in source_lights(a,p[None,:],probe,wrong_infinite_point):
        d=dd[0];e=ee[0];nl=max(0.,n@d);nv=max(0.,n@view)
        if nl==0. or nv==0.:continue
        if blockers(shapes,p[None,:],dd,end,skip=2)[0]:continue
        visibility=grid.trans(p[None,:],dd,0.,end)[0]
        half=unit(d+view);nh=max(0.,n@half);vh=np.clip(view@half,0,1)
        a2=ROUGH**4;f0=.04*(1-METAL)+COLOR*METAL
        f=f0+(1-f0)*(1-vh)**5
        Dg=a2/(math.pi*(1+nh*nh*(a2-1))**2)
        G=.5/(nl*math.sqrt(nv*nv*(1-a2)+a2)+nv*math.sqrt(nl*nl*(1-a2)+a2))
        br=(1-METAL)*(1-f)*COLOR/math.pi+f*Dg*G
        rgb+=e*nl*br*visibility
    return rgb


def optical_sample(a,grid,origin,d,base,shapes,nodes,weights,probe=(),wrong_infinite_point=False):
    terminal=PHOTO_Z/d[2]*np.linalg.norm(d) if d[2]>0 else 4e9
    norm=np.linalg.norm(d);d=d/norm
    virtual=False
    for i,p in enumerate(shapes):
        t,ok=patch_hit(p,origin,d)
        if bool(ok) and t>=.1*norm and t<terminal:
            terminal=float(t);virtual=i==2
    rgb=surface_rgb(a,grid,origin+d*terminal,-d,shapes,probe,wrong_infinite_point) if virtual else base
    aa,bb,rr=grid.partition(origin,d,.1*norm,terminal)
    trans=np.ones(3);added=np.zeros(3);occupied=0
    for lo,hi,rho in zip(aa[0],bb[0],rr[0]):
        if not rho:continue
        length=hi-lo;occupied+=1
        tau=grid.ext*rho*length;loss=-np.expm1(-tau)
        factor=np.divide(loss,tau,out=np.ones_like(tau),where=tau!=0.)
        added+=trans*rho*grid.emission*length*factor
        if a['scene']['lights'] or a['options'].get('area_lights') or probe:
            for c in range(3):
                if tau[c]==0. or grid.albedo[c]==0. or trans[c]==0.:continue
                # Independent optical quantile formula. All light-path
                # extinction is independently intersected with every axis
                # grid plane in one vectorized calculation.
                s=-np.log1p(-nodes*loss[c])/(grid.ext[c]*rho)
                p=origin+(lo+s)[:,None]*d
                L=scatter_source(a,grid,p,d,c,shapes,probe,wrong_infinite_point)
                added[c]+=trans[c]*grid.albedo[c]*loss[c]*float(weights@L)
        trans*=np.exp(-tau)
    return trans*rgb+added,virtual,occupied


def rays(a,w,h):
    g=a['options']['pixel_grid'];y,x,sy,sx=np.indices((h,w,g,g))
    p=np.stack([x+(sx+.5)/g,y+(sy+.5)/g],-1)
    if a.get('calibrated_lens'):
        l=a['calibrated_lens'];q=inverse(l,p);xy=(q-[l['cx_px'],l['cy_px']])/l['focal_px']
    else:xy=(p-[w/2,h/2])/h
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1)


def oracle(a,p,order=None,probe=(),wrong_infinite_point=False):
    h,w=p.shape[:2];grid=OracleGrid(a['volume']);d=rays(a,w,h);g=a['options']['pixel_grid'];ns=a['shutter']['samples']
    q=order or a['volume']['quadrature_samples']
    nodes,weights=leggauss(q);nodes=(nodes+1)/2;weights=weights/2
    shapes=PATCHES if a['scene']['nodes'] else []
    out=p.copy();untouched=np.ones((h,w),bool);occupied=virtual_hits=0
    for y in range(h):
        for x in range(w):
            base=p[y,x,:3].astype(float);sum_rgb=np.zeros(3);changed=False
            for sy in range(g):
                for sx in range(g):
                    rgb,virt,n=optical_sample(a,grid,np.zeros(3),d[y,x,sy,sx],base,shapes,nodes,weights,probe,wrong_infinite_point)
                    sum_rgb+=rgb;occupied+=n*ns;virtual_hits+=int(virt)*ns
                    changed|=virt or not np.array_equal(rgb,base)
            if changed:out[y,x,:3]=sum_rgb/(g*g);untouched[y,x]=False
    return out,untouched,dict(occupied_volume_intervals=occupied,virtual_primary_subsamples=virtual_hits)


def verify_oracle(a,pictures,plates,result,order=None,probe=()):
    rr=[]
    for i,(pic,p) in enumerate(zip(pictures,plates)):
        q,same,counts=oracle(a,p,order,probe)
        native=result['frame_stats'][i]['stats']
        np.testing.assert_allclose(pic,q,rtol=0.,atol=2e-6)
        np.testing.assert_array_equal(pic[same].view('u4'),p[same].view('u4'))
        assert all(native[key]==value for key,value in counts.items()),(native,counts)
        rr.append(dict(max_abs=float(np.max(abs(pic.astype(float)-q))),exact_original_pixels=int(same.sum()),native=native,independent=counts))
    return rr


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        # Independent homogeneous front/back collinear analytic formula.
        h=w=17;p=plate_values(FIRST,w,h);s=out/'analytic-plate';m,d=write_sequence(s,[p])
        v=homogeneous();tau=np.array(v['extinction_per_density_unit'])*np.float32(1.2)
        albedo=np.array(v['scattering_albedo_rgb']);g=v['phase_g']
        emission=np.array(v['emission_per_density_unit'])*np.float32(1.2)*(-np.expm1(-tau))/tau
        frontphase=(1-g*g)/(4*math.pi*(1+g*g+2*g)**1.5)
        backphase=(1-g*g)/(4*math.pi*(1+g*g-2*g)**1.5)
        truth_front=p[8,8,:3]*np.exp(-tau)+emission+albedo*RAD*frontphase*(-np.expm1(-2*tau))/2
        truth_back=p[8,8,:3]*np.exp(-tau)+emission+albedo*RAD*backphase*tau*np.exp(-tau)
        a=authored(s,d,out/'front',w,h,v,lighting='front')
        fr=k.call(C,**a);pic,rep=verify_package(k,fr,out/'front',[p],m)
        err=float(np.max(abs(pic[0][8,8,:3]-truth_front)))
        assert err<1e-6
        report['analytic_front']=dict(max_abs=err,oracle=verify_oracle(a,pic,[p],fr),timeline=rep)
        errors=[]
        for order in [2,4,8,16]:
            vv=copy.deepcopy(v);vv['quadrature_samples']=order
            aa=authored(s,d,out/f'back-q{order}',w,h,vv,lighting='back')
            rr=k.call(C,**aa);pic=read(out/f'back-q{order}'/fname(FIRST))
            errors.append(float(np.max(abs(pic[8,8,:3]-truth_back))))
            verify_oracle(aa,[pic],[p],rr)
        assert errors[-1]<1e-6 and errors[-1]<errors[0]
        report['analytic_back_errors_by_order']=errors

        # Heterogeneous, signed/HDR outside and explicit calibrated lattice.
        w,h=24,18;plates=[plate_values(FIRST+i,w,h) for i in range(2)]
        s2=out/'heterogeneous-plate';m2,d2=write_sequence(s2,plates)
        a=authored(s2,d2,out/'absorption-emission',w,h,heterogeneous(False),grid=2,samples=2,calibrated=True)
        ar=k.call(C,**a);pics,replay=verify_package(k,ar,out/'absorption-emission',plates,m2)
        report['heterogeneous_absorb_emit']=verify_oracle(a,pics,plates,ar);report['heterogeneous_timeline']=replay
        zero=copy.deepcopy(a);zero['output_dir']=str(out/'zero-density');zero['volume']['density']=[0.]*len(a['volume']['density'])
        zr=k.call(C,**zero)
        for i,plate in enumerate(plates):np.testing.assert_array_equal(read(out/'zero-density'/fname(FIRST+i)).view('u4'),plate.view('u4'))
        report['zero_density_exact_words']=sum(p.size for p in plates)

        # Actual heterogeneous medium with finite point light, real opaque
        # foreground depth, off-axis light blocker and a volume-attenuated
        # virtual GGX panel. Numerical quadrature convergence is scoped,
        # not an invented global error certificate for discontinuities.
        w,h=20,16;plate=plate_values(FIRST,w,h);s3=out/'mixed-plate';m3,d3=write_sequence(s3,[plate])
        a=authored(s3,d3,out/'mixed-q8',w,h,heterogeneous(),geometry=True,lighting='mixed',grid=1,samples=1,calibrated=True)
        rr=k.call(C,**a);pics,replay=verify_package(k,rr,out/'mixed-q8',[plate],m3)
        report['actual_geometric_mixed']=verify_oracle(a,pics,[plate],rr);report['mixed_timeline']=replay
        st=rr['frame_stats'][0]['stats']
        assert st['scattering_blocked_rays']>0 and st['virtual_primary_subsamples']>0 and st['virtual_surface_light_rays']>0
        infinite,_,_=oracle(a,plate,8,wrong_infinite_point=True)
        err_infinite=float(np.max(abs(pics[0].astype(float)-infinite)))
        assert err_infinite>.005
        report['wrong_infinite_point_max_abs']=err_infinite
        truth,_,_=oracle(a,plate,64)
        convergence=[]
        for order in [2,4,16]:
            b=copy.deepcopy(a);b['volume']['quadrature_samples']=order;b['output_dir']=str(out/f'mixed-q{order}')
            r=k.call(C,**b);pic=read(out/f'mixed-q{order}'/fname(FIRST))
            verify_oracle(b,[pic],[plate],r)
            convergence.append(dict(order=order,max_abs=float(np.max(abs(pic.astype(float)-truth))),mean_abs=float(np.mean(abs(pic.astype(float)-truth)))))
        convergence.append(dict(order=8,max_abs=float(np.max(abs(pics[0].astype(float)-truth))),mean_abs=float(np.mean(abs(pics[0].astype(float)-truth)))))
        convergence.sort(key=lambda row:row['order']);report['mixed_convergence_vs_independent_q64']=convergence
        assert all(np.isfinite(v['max_abs']) for v in convergence)
        assert convergence[-1]['mean_abs']<convergence[0]['mean_abs']
        # Bounded direct finite area and reviewed spherical single-scatter
        # use the same physical phase and voxel transmittance, independently
        # evaluated from source quadrature positions/directions.
        small=plate_values(FIRST,9,9);small_src=out/'area-probe-source';sm,sd=write_sequence(small_src,[small])
        area=authored(small_src,sd,out/'area-volume',9,9,homogeneous())
        area['options']['area_lights']=[dict(center=[-.5,.4,0.],normal=[0,0,1],u_axis=[1,0,0],half_size=[.5,.4],radiance=[4.,2.5,1.8],samples_per_axis=2)]
        ar=k.call(C,**area);ap=read(out/'area-volume'/fname(FIRST))
        report['finite_area']=verify_oracle(area,[ap],[small],ar)
        values=map_values();rot=13.;pd=probe_file(out/'reviewed-volume-dome.exr',values,4,rot)
        dome=authored(small_src,sd,out/'probe-volume',9,9,homogeneous());dome['reviewed_environment']=pd
        dr=k.call(C,**dome);dp=read(out/'probe-volume'/fname(FIRST))
        report['reviewed_probe']=verify_oracle(dome,[dp],[small],dr,probe=directions(values,4,rot))


        def fail(name,b,needle):
            dst=out/f'refused-{name}';b=dict(b,output_dir=str(dst))
            try:k.call(C,**b)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not dst.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b['volume']['density'][0]=-1.;fail('negative-density',b,'density grid')
        b=copy.deepcopy(a);b['volume']['density'].pop();fail('incomplete-density',b,'density grid')
        b=copy.deepcopy(a);b['volume']['scattering_albedo_rgb']=[1.01,.2,.3];fail('invalid-albedo',b,'albedo')
        b=copy.deepcopy(a);b['volume']['phase_g']=1.;fail('invalid-phase',b,'phase g')
        b=copy.deepcopy(a);b['options']['receiver']['center'][2]=3.;fail('terminal-intersects-volume',b,'camera-facing side')
        b=copy.deepcopy(a);b['options']['receiver']['half_size']=[.1,.1];fail('ambiguous-terminal-coverage',b,'no declared frozen photo terminal')
        b=copy.deepcopy(a);b['options']['photo_terminal_contract']='guess_depth';fail('unsupported-depth',b,'visible_frozen_radiance_terminal')
        b=copy.deepcopy(a);b['thin_absorbers']=[];fail('unsupported-transparent-transport',b,'unknown argument')
        b=copy.deepcopy(a);b['volume']['multiple_scattering']=True;fail('unsupported-multiple-scatter',b,'unknown field')
        b=copy.deepcopy(a);b['scene']['camera']['near']=2.2;fail('near-clipped-volume',b,'near plane')
        published={f:sha(f) for f in (out/'mixed-q8').iterdir()}
        try:k.call(C,**a)
        except KimoError:assert published=={f:sha(f) for f in (out/'mixed-q8').iterdir()}
        else:raise AssertionError('overwrote verified previous volume shot')
        assert sha(s3/fname(FIRST))==m3['frames'][0]['sha256']
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

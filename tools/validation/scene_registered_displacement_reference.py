#!/usr/bin/env python3
"""Independent regular-grid tessellation of an authored rectangular chart,
raw TIFF scalar interpolation, actual triangle/depth/shadow ray oracle and
ASWF FLOAT32 native EXR/timeline comparison. Native dicing is not the oracle."""
import argparse, copy, hashlib, json, math, os, struct
from pathlib import Path
import numpy as np
import OpenEXR as exr
import tifffile
from scene_registered_sequence_reference import Kimo,KimoError,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_texture_reference import reviewed_tiff
from scene_registered_lens_reference import calibration,apply,inverse
from scene_registered_cutout_reference import matrix
from scene_registered_reflection_stock import raycast

C='render_scene3d_registered_displacement_sequence'
ORDINARY='render_scene3d_registered_composite_sequence'
FIRST=11;RATE=(25,1)
LIGHT=np.array([.73,.19,1.])
BOUNDS=(-.875,.875,-.625,.625)
VALUES=np.array([[18700,37000,43000,51000,41000,22500,39000],
                 [24000,41000,62000,27000,60000,43800,50000],
                 [28000,53000,32500,58500,36000,19200,42000],
                 [39000,19800,44000,64500,51000,34500,57000],
                 [32000,38000,54000,34000,59000,39000,23000]],'u2')


def unit(v):
    v=np.asarray(v,float);return v/np.linalg.norm(v,axis=-1,keepdims=True)


def write_map(path,a):
    return reviewed_tiff(path,np.repeat(np.asarray(a,'u2')[...,None],3,-1),dict(kind='data'))


def sample(v,values):
    """Numerical texture oracle; clamped bilinear texel-center lookup in
    original raw integer data, no gamma/mips and only one FLOAT32 storage cast."""
    q=(np.asarray(values,dtype=float)/65535.).astype('f4').astype(float)
    h,w=q.shape;x,y=v[...,0]*w-.5,v[...,1]*h-.5
    ix=np.floor(x).astype(int);iy=np.floor(y).astype(int);tx=x-ix;ty=y-iy
    a=q[np.clip(iy,0,h-1),np.clip(ix,0,w-1)]
    b=q[np.clip(iy,0,h-1),np.clip(ix+1,0,w-1)]
    c=q[np.clip(iy+1,0,h-1),np.clip(ix,0,w-1)]
    d=q[np.clip(iy+1,0,h-1),np.clip(ix+1,0,w-1)]
    return (a*(1-tx)+b*tx)*(1-ty)+(c*(1-tx)+d*tx)*ty


def grid(n,bounds):
    x0,x1,y0,y1=bounds;y,x=np.mgrid[:n+1,:n+1];uv=np.stack([x/n,y/n],-1).reshape(-1,2)
    p=np.column_stack([x0+(x1-x0)*uv[:,0],y0+(y1-y0)*uv[:,1],np.zeros(len(uv))]).astype('f4')
    fs=[]
    for j in range(n):
        for i in range(n):
            a=j*(n+1)+i;b=a+1;c=a+n+2;d=a+n+1
            fs.extend([[a,c,b],[a,d,c]])
    return p,uv.astype('f4'),np.array(fs,'u4')


def frames_for(p,uv,fs):
    """Independent area-weighted differential geometric frames of actual
    rounded positions, calculated with a vectorized indexed face reduction."""
    p64=p.astype(float);uv64=uv.astype(float)
    a,b,c=np.moveaxis(p64[fs],1,0);e1=b-a;e2=c-a
    au,bu,cu=np.moveaxis(uv64[fs],1,0);du=bu-au;dv=cu-au
    raw=np.cross(e1,e2);area=np.linalg.norm(raw,axis=-1)
    det=du[:,0]*dv[:,1]-du[:,1]*dv[:,0]
    ts=(e1*dv[:,1:]-e2*du[:,1:])/det[:,None]
    bs=(e2*du[:,:1]-e1*dv[:,:1])/det[:,None]
    ns=np.zeros_like(p64);tu=np.zeros_like(p64);bv=np.zeros_like(p64)
    for j in range(3):
        np.add.at(ns,fs[:,j],raw);np.add.at(tu,fs[:,j],ts*area[:,None]);np.add.at(bv,fs[:,j],bs*area[:,None])
    n=unit(ns);t=unit(tu-n*np.sum(n*tu,axis=-1,keepdims=True))
    sign=np.sign(np.sum(np.cross(n,t)*bv,axis=-1))
    assert np.all(sign==-1)
    assert np.min(np.sum(unit(raw)[:,None,:]*n[fs],axis=-1))>0
    return n.astype('f4'),np.column_stack([t,sign]).astype('f4')


def stream(p,uv,fs,n=None,t=None):
    if n is None:n=np.tile([0.,0.,-1.],(len(p),1)).astype('f4')
    if t is None:t=np.tile([1.,0.,0.,-1.],(len(p),1)).astype('f4')
    return dict(kind='stream',stream=dict(vertices=[dict(position=a.tolist(),uv=b.tolist(),normal=c.tolist(),tangent=d.tolist()) for a,b,c,d in zip(p,uv,n,t)],
                                           indices=fs.tolist()))


def base(bounds=BOUNDS,cells=1):
    return stream(*grid(cells,bounds))


def explicit(values,n,bounds=BOUNDS,cells=1,amplitude=.82,midlevel=.25,normal_only=False):
    p,uv,fs=grid(n*cells,bounds)
    heights=amplitude*(sample(uv.astype(float),values)-midlevel)
    q=p.copy();q[:,2]=(p[:,2].astype(float)-heights).astype('f4')
    nn,tt=frames_for(q,uv,fs)
    return stream(p if normal_only else q,uv,fs,nn,tt),q[fs].astype(float),heights


def exact_ordered_stream_hash(geo,n,bounds,cells):
    """Independent hash of full actual expected native ABI words, including
    normals and tangents. Enumerate integer global-grid coordinates in the
    documented face/lattice visitation order (not Kimo's shared-key map).
    Reduce actual rounded triangle differential frames in this triangle order
    to eliminate the benign summation-order difference of the vector oracle."""
    count=n*cells+1;seen={};order=[];faces=[]
    _,uv,base_fs=grid(cells,bounds)
    for face in base_fs:
        ij=np.rint(uv[face]*(n*cells)).astype(int);coords={}
        for i in range(n+1):
            for j in range(n-i+1):
                x,y=((n-i-j)*ij[0]+i*ij[1]+j*ij[2])//n
                key=int(y*count+x)
                if key not in seen:seen[key]=len(order);order.append(key)
                coords[i,j]=seen[key]
        for i in range(n):
            for j in range(n-i):
                faces.append([coords[i,j],coords[i+1,j],coords[i,j+1]])
                if i+j+1<n:faces.append([coords[i+1,j],coords[i+1,j+1],coords[i,j+1]])
    vs=[geo['stream']['vertices'][i] for i in order]
    pos=np.array([v['position'] for v in vs],float);uv=np.array([v['uv'] for v in vs],float)
    sums=np.zeros((len(vs),3,3),float)
    for f in faces:
        a,b,c=pos[f];u,w=uv[f[1]]-uv[f[0]];s,t=uv[f[2]]-uv[f[0]]
        det=u*t-w*s;e=b-a;h=c-a;raw=np.cross(e,h)
        area=math.hypot(math.hypot(raw[0],raw[1]),raw[2])
        tan=(e*t-h*w)/det;bitan=(h*u-e*s)/det
        for i in f:sums[i,0]+=raw;sums[i,1]+=tan*area;sums[i,2]+=bitan*area
    def norm(v):
        q=v/max(abs(v));return q/math.hypot(math.hypot(q[0],q[1]),q[2])
    records=[]
    for i,(ns,ts,bs) in enumerate(sums):
        normal=norm(ns);tan=norm(ts-normal*sum(normal*ts))
        sign=-1 if sum(np.cross(normal,tan)*norm(bs))<0 else 1
        records.append(list(pos[i])+list(normal)+list(uv[i])+list(tan)+[sign])
    words=np.array(records,'<f4')
    return hashlib.sha256(struct.pack('<QQ',len(words),len(faces))+words.tobytes()+np.array(faces,'<u4').tobytes()).hexdigest()


def strip(a,geo,out):
    a=copy.deepcopy(a);a['scene']['sources'][0]=geo;a.pop('displacements');a.pop('reviewed_displacement_maps');a['output_dir']=str(out)
    return a


def authored(src,digest,out,map_entry,w,h,values=VALUES,bounds=BOUNDS,cells=1,n=8,amplitude=.82,midlevel=.25,grid_samples=2,calibrated=True):
    scene=dict(sources=[base(bounds,cells)],
               nodes=[dict(source=0,material=0,world=matrix(-.71,-.19,3.15)),
                      dict(source=0,material=1,world=matrix(.89,.32,3.82))],
               materials=[dict(mat(),albedo=[.42,.28,.12],metallic=.48,roughness=.53,double_sided=True),
                          dict(mat(),albedo=[.12,.38,.47],metallic=.33,roughness=.48,double_sided=True)],
               lights=[dict(kind='directional',travel_direction=LIGHT.tolist(),radiance=[2.2,1.7,1.1])],
               camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    a=dict(scene=scene,animation={},options=dict(receiver=dict(center=[0.,0.,6.],normal=[0,0,-1],u_axis=[1,0,0],half_size=[7.,5.]),
        ambient_irradiance=[.38,.44,.62],pixel_grid=grid_samples),
        registration='per_frame_frozen_pinhole',shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out),
        reviewed_displacement_maps=[map_entry],displacements=[dict(source=0,map=0,subdivisions=n,amplitude=amplitude,midlevel=midlevel,direction=dict(kind='constant',unit=[0.,0.,-1.]))])
    if calibrated:a=apply(a,calibration(w,h))
    return a


def world_triangles(a,geo):
    st=geo['stream'];p=np.array([v['position'] for v in st['vertices']],float)
    fs=np.array(st['indices'])
    tr=[]
    for node in a['scene']['nodes']:
        m=np.array(node['world'],float);q=(p@m[:3,:3].T+m[:3,3]).astype('f4').astype(float)
        tr.append(q[fs])
    return np.concatenate(tr)


def camera_rays(a,w,h):
    g=a['options']['pixel_grid'];y,x,sy,sx=np.indices((h,w,g,g))
    uv=np.stack([x+(sx+.5)/g,y+(sy+.5)/g],-1)
    if a.get('calibrated_lens'):
        l=a['calibrated_lens'];ideal=inverse(l,uv);xy=(ideal-[l['cx_px'],l['cy_px']])/l['focal_px']
    else:xy=(uv-[w/2,h/2])/h
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1)


def bounded_raycast(tris,o,d,near):
    """Independent exact Moller-Trumbore after conservative ray/whole mesh
    slab prefilter. It never uses coverage from the actual output image."""
    lo=tris.min(axis=(0,1))-1e-7;hi=tris.max(axis=(0,1))+1e-7
    parallel=d==0.;valid=np.all(~parallel|((o>=lo)&(o<=hi)),axis=-1)
    with np.errstate(divide='ignore',invalid='ignore'):
        a=(lo-o)/d;b=(hi-o)/d
    enter=np.where(parallel,-np.inf,np.minimum(a,b)).max(axis=-1)
    exit=np.where(parallel,np.inf,np.maximum(a,b)).min(axis=-1)
    ids=np.flatnonzero(valid&(exit>=np.maximum(near,enter)))
    best=np.full(len(d),4e9)
    if len(ids):best[ids]=raycast(tris,o[ids],d[ids],near)
    return best


def coverage(a,geo,w,h):
    dr=camera_rays(a,w,h);shape=dr.shape[:-1];d=dr.reshape(-1,3);o=np.zeros_like(d)
    tris=world_triangles(a,geo)
    # All independent camera and directional receiver shadow ray depths.
    depth=bounded_raycast(tris,o,d,.1)
    rec=a['options']['receiver'];z=rec['center'][2];p=d*z
    visible=(np.abs(p[:,0]-rec['center'][0])<=rec['half_size'][0])&(np.abs(p[:,1]-rec['center'][1])<=rec['half_size'][1])
    fg=(depth<4e9)&(~visible|(depth<z));recv=visible&~fg
    light=unit(-np.array(a['scene']['lights'][0]['travel_direction']))
    sd=np.broadcast_to(light,(int(recv.sum()),3));ids=np.flatnonzero(recv)
    block=np.zeros(len(d),bool);block[ids]=bounded_raycast(tris,p[ids],sd,1e-8)<4e9
    mask=np.any((fg|block).reshape(shape),axis=(2,3))
    return dict(fg=fg,blocks=block,mask=mask,depth=depth,receiver=recv)


def plate_values(f,w,h):
    y,x=np.mgrid[:h,:w]
    return np.stack([.24+.005*x+.013*(f-FIRST),.17+.012*y,.3+.018*((x+y)%8),np.ones_like(x)],-1).astype('f4')


def compare(k,a,values,plates,manifest,out,full_replay=True,bounds=BOUNDS,cells=1):
    b=a['displacements'][0];geo,tr,heights=explicit(values,b['subdivisions'],bounds,cells,b['amplitude'],b['midlevel'])
    dst=Path(a['output_dir']);r=k.call(C,**a)
    old=strip(a,geo,out/'independent-explicit-native-stream');er=k.call(ORDINARY,**old)
    pic,replay=verify_package(k,r,dst,plates,manifest,first=manifest['first_frame'],rate=RATE)
    w,h=manifest['width'],manifest['height']
    cov=coverage(a,geo,w,h);flat=coverage(a,a['scene']['sources'][0],w,h)
    stats=r['geometric_displacement_stats'];g=stats['sources'][0]
    assert g['diced_vertices']==len(geo['stream']['vertices']) and g['diced_triangles']==len(geo['stream']['indices'])
    independent_hash=exact_ordered_stream_hash(geo,b['subdivisions'],bounds,cells)
    assert independent_hash==g['diced_stream_sha256'],(independent_hash,g['diced_stream_sha256'])
    assert g['sampled_vertices']*4==stats['actual_map_texel_fetches']==stats['planned_map_texel_fetches']
    if 'actual_unique_scalar_validation_texels' in stats:
        assert stats['actual_unique_scalar_validation_texels']==values.size
    assert g['instances']==len(a['scene']['nodes']) and stats['planned_instanced_triangles_per_tap']==g['diced_triangles']*g['instances']
    assert abs(g['max_abs_displacement']-np.max(abs(heights)))<1e-7
    assert g['changed_vertices']>0 and g['min_displaced_facet_cosine']>0 and g['min_shading_facet_cosine']>0
    report=[]
    for i,p in enumerate(pic):
        f=manifest['first_frame']+i;ref=read(Path(old['output_dir'])/fname(f),f,RATE)
        error=float(np.max(abs(p.astype(float)-ref.astype(float))))
        np.testing.assert_allclose(p,ref,rtol=0.,atol=3e-6)
        st=r['frame_stats'][i]['stats']
        assert st['foreground_subsamples']==int(cov['fg'].sum())
        assert st['receiver_blocked_rays']==int(cov['blocks'].sum())
        np.testing.assert_array_equal(p[~cov['mask']].view('u4'),plates[i][~cov['mask']].view('u4'))
        report.append(dict(max_abs_explicit_stream_error=error,exact_words=int((p.view('u4')==ref.view('u4')).sum()),total_words=p.size,
            independent_exact_diced_stream_sha256=independent_hash,
            exterior_pixels=int((~cov['mask']).sum()),actual_foreground=int(cov['fg'].sum()),actual_shadow_rays=int(cov['blocks'].sum()),
            flat_foreground=int(flat['fg'].sum()),flat_shadow_rays=int(flat['blocks'].sum()),
            independently_changed_silhouette_samples=int((cov['fg']!=flat['fg']).sum()),
            independently_changed_receiver_shadow_samples=int((cov['blocks']!=flat['blocks']).sum()),actual_native=st))
    assert report[0]['independently_changed_silhouette_samples']>0 and report[0]['independently_changed_receiver_shadow_samples']>0
    prov=json.loads((dst/'provenance.json').read_text());assert prov['scene']==a['scene']
    assert prov['geometric_displacement']['bindings']==a['displacements'] and prov['geometric_displacement']['stats']==stats
    return pic,report,replay,stats,geo,cov,flat


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True);mappath=out/'reviewed-height.tiff';entry=write_map(mappath,VALUES)
    w,h=40,24;plates=[plate_values(i,w,h) for i in range(FIRST,FIRST+2)]
    src=out/'reviewed-photo';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
    a=authored(src,digest,out/'native-diced',entry,w,h)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,map_sha256=entry['sha256'])
    with Kimo(exe=str(exe),timeout=300.) as k:
        pics,records,replay,stats,geo,cov,flat=compare(k,a,VALUES,plates,manifest,out)
        both=cov['fg']&flat['fg'];depth=float(np.max(abs(cov['depth'][both]-flat['depth'][both])));assert depth>.1
        report.update(independent=records,timeline=replay,geometry=stats,independent_common_ray_max_depth_change=depth)
        # Neutral scale is exact original stream and frame identity, not a
        # subdivided or recomputed-normal approximation.
        neutral=copy.deepcopy(a);neutral['displacements'][0]['amplitude']=0.;neutral['output_dir']=str(out/'neutral')
        nr=k.call(C,**neutral);flat_request=strip(a,a['scene']['sources'][0],out/'flat')
        fr=k.call(ORDINARY,**flat_request)
        ns=nr['geometric_displacement_stats']['sources'][0];assert ns['neutral_original_stream'] and ns['input_stream_sha256']==ns['diced_stream_sha256']
        exact=0
        for f in range(FIRST,FIRST+2):
            p=read(out/'neutral'/fname(f),f,RATE);q=read(out/'flat'/fname(f),f,RATE)
            np.testing.assert_array_equal(p.view('u4'),q.view('u4'));exact+=p.size
        report['neutral_exact_words']=exact
        # Normal-only wrong substitute has the same flat silhouettes/shadow
        # depths, but actually altered shading from the independent relief.
        b=a['displacements'][0];bump,_,_=explicit(VALUES,b['subdivisions'],amplitude=b['amplitude'],midlevel=b['midlevel'],normal_only=True)
        wrong=strip(a,bump,out/'wrong-bump-only');wr=k.call(ORDINARY,**wrong)
        for i in range(len(plates)):
            st=wr['frame_stats'][i]['stats']
            assert st['foreground_subsamples']==int(flat['fg'].sum()) and st['receiver_blocked_rays']==int(flat['blocks'].sum())
        report['wrong_bump_only_max_abs']=max(float(np.max(abs(p.astype(float)-read(out/'wrong-bump-only'/fname(FIRST+i),FIRST+i,RATE)))) for i,p in enumerate(pics))
        assert report['wrong_bump_only_max_abs']>.1
        # Real primary depth witness: move original finite receiver in front
        # of both undisplaced instances; raised geometry crosses it.
        z=copy.deepcopy(a);z['options']['receiver']['center'][2]=2.93;z['output_dir']=str(out/'depth-witness')
        z['registration']='per_frame_frozen_pinhole';z.pop('calibrated_lens')
        rr=k.call(C,**z);zc=coverage(z,geo,w,h);zf=coverage(z,a['scene']['sources'][0],w,h)
        assert zc['fg'].sum()>0 and zf['fg'].sum()==0
        assert all(q['stats']['foreground_subsamples']==int(zc['fg'].sum()) for q in rr['frame_stats'])
        report['depth_witness']={'actual_raised_in_front_of_plane_samples':int(zc['fg'].sum()),'undisplaced_in_front':0,'receiver_z':2.93}
        # Authored vertex normal mode is identical for the planar input.
        normals=copy.deepcopy(a);normals['displacements'][0]['direction']={'kind':'authored_vertex_normals'}
        normals['output_dir']=str(out/'authored-normal-direction')
        rr=k.call(C,**normals)
        assert rr['geometric_displacement_stats']['sources'][0]['diced_stream_sha256']==stats['sources'][0]['diced_stream_sha256']
        for i,p in enumerate(pics):np.testing.assert_array_equal(p.view('u4'),read(out/'authored-normal-direction'/fname(FIRST+i),FIRST+i,RATE).view('u4'))
        # Actual moving rigid instances over the exact two shutter tap
        # centers. Independently transform geometry and raycast each tap;
        # original photographed pixel is frozen over that exposure.
        moving=copy.deepcopy(a);moving['output_dir']=str(out/'moving-native')
        moving['shutter']=dict(open_offset=-1,close_offset=1,denominator=2,samples=2)
        times=[(4*f+j)/100. for f in range(FIRST,FIRST+2) for j in (-1,1)]
        poses=[[-.85,-.21,3.15],[-.55,-.19,3.15],[-.24,-.15,3.15],[.08,-.13,3.15]]
        moving['animation']={'nodes':[dict(node=0,translation=dict(times=times,values=poses))]}
        mr=k.call(C,**moving)
        moved=strip(moving,geo,out/'moving-explicit-reference');k.call(ORDINARY,**moved)
        moving_records=[]
        for i,p in enumerate(plates):
            frame=FIRST+i;fg=blocked=0;changed=np.zeros(p.shape[:2],bool)
            for j in range(2):
                q=copy.deepcopy(moving);q['scene']['nodes'][0]['world']=matrix(*poses[2*i+j])
                cv=coverage(q,geo,w,h);fg+=int(cv['fg'].sum());blocked+=int(cv['blocks'].sum());changed|=cv['mask']
            actual=read(out/'moving-native'/fname(frame),frame,RATE);reference=read(out/'moving-explicit-reference'/fname(frame),frame,RATE)
            np.testing.assert_allclose(actual,reference,rtol=0.,atol=3e-6)
            np.testing.assert_array_equal(actual[~changed].view('u4'),p[~changed].view('u4'))
            st=mr['frame_stats'][i]['stats'];assert st['foreground_subsamples']==fg and st['receiver_blocked_rays']==blocked
            assert mr['frame_plan'][i]['tap_times_seconds']==times[2*i:2*i+2]
            moving_records.append(dict(frame=frame,actual_foreground_samples=fg,actual_blocked_rays=blocked,
                    untouched_original_pixels=int((~changed).sum()),max_abs_explicit_stream_error=float(np.max(abs(actual.astype(float)-reference.astype(float))))))
        assert mr['compiled_triangle_samples']==mr['geometric_displacement_stats']['planned_instanced_triangles_all_taps']
        report['moving_shutter']=moving_records
        # Exact same-stat source replacement rejected before publication.
        bad=[]
        def refuse(name,edit,match=None):
            q=copy.deepcopy(a);dest=out/('refuse-'+name);q['output_dir']=str(dest);edit(q)
            try:k.call(C,**q)
            except KimoError as e:
                if match:assert match in str(e),(name,str(e))
                assert not dest.exists();bad.append([name,str(e).splitlines()[0]])
            else:raise AssertionError(name+' accepted')
        def seam(q):
            s=q['scene']['sources'][0]['stream'];s['vertices'].append(copy.deepcopy(s['vertices'][0]));s['indices'][1][0]=4
        refuse('duplicate-seam',seam,'ambiguous seam')
        refuse('uv-degenerate',lambda q:q['scene']['sources'][0]['stream']['vertices'][1].update(uv=[0.,0.]),'degenerate source UV')
        refuse('non-unit',lambda q:q['displacements'][0].update(direction=dict(kind='constant',unit=[0,0,-2])),'unit displacement direction')
        refuse('color-map',lambda q:q['reviewed_displacement_maps'][0].update(domain=dict(kind='color',gamut_id=0,transfer='srgb')),'raw scalar data')
        refuse('transformed-map',lambda q:q['reviewed_displacement_maps'][0].update(transform=dict(offset=[.1,0])),'identity UV')
        color=np.repeat(VALUES[...,None],3,-1);color[0,0,1]+=1
        nongray=reviewed_tiff(out/'non-scalar.tiff',color,dict(kind='data'))
        refuse('not-scalar',lambda q:q.update(reviewed_displacement_maps=[nongray]),'raw scalar data map')
        refuse('unsupported-combined',lambda q:q.update(thin_absorbers=[]))
        refuse('invalid-binding',lambda q:q['displacements'][0].update(source=7),'unique bound stream')
        def too_many(q):
            q['displacements'][0]['subdivisions']=16
            q['scene']['nodes']=[copy.deepcopy(q['scene']['nodes'][0]) for _ in range(256)]
            q['shutter']=dict(open_offset=-1,close_offset=1,denominator=2,samples=8)
        refuse('temporal-geometry-budget',too_many,'limit_exceeded')
        original=mappath.read_bytes();mtime=mappath.stat()
        other=out/'same-size-other.tiff';write_map(other,VALUES[::-1].copy());replacement=other.read_bytes()
        assert len(replacement)==len(original) and replacement!=original
        mappath.write_bytes(replacement);os.utime(mappath,ns=(mtime.st_atime_ns,mtime.st_mtime_ns))
        try:refuse('stale-map-same-stat',lambda q:None,'SHA256 mismatch')
        finally:mappath.write_bytes(original);os.utime(mappath,ns=(mtime.st_atime_ns,mtime.st_mtime_ns))
        # The final resource-hardening candidate also charges the exact unique
        # decoded scalar validation, not only four fetches per diced vertex.
        # A one-pixel plate fits the ray cap; 324 dicing reads alone would fit
        # max_samples=340, but the 35 extra original scalar validations cannot.
        if 'actual_unique_scalar_validation_texels' in stats:
            tiny=out/'scalar-budget-source';_,td=write_sequence(tiny,[np.ones((1,1,4),'f4')],first=FIRST,rate=RATE)
            q=authored(tiny,td,out/'refuse-scalar-validation-budget',entry,1,1,grid_samples=1,calibrated=False)
            k.call('set_limits',max_samples=340)
            try:
                try:k.call(C,**q)
                except KimoError as e:
                    assert 'displacement scalar validation plus interpolation texel work' in str(e),str(e)
                    assert not Path(q['output_dir']).exists();bad.append(['scalar-validation-budget',str(e).splitlines()[0]])
                else:raise AssertionError('combined scalar validation + interpolation cap bypass')
            finally:k.call('set_limits',max_samples=None)
        # Occupied destination must not be replaced by a valid displacement.
        old=(out/'native-diced'/'manifest.json').read_bytes()
        try:k.call(C,**a)
        except KimoError:pass
        else:raise AssertionError('occupied destination accepted')
        assert old==(out/'native-diced'/'manifest.json').read_bytes()
        report['refusals']=bad
    assert sha(mappath)==entry['sha256'] and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

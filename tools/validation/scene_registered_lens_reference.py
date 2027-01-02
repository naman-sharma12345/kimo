#!/usr/bin/env python3
"""Independent distorted-pixel inverse, numerical inverse-ray derivative,
texture footprint, actual articulated/cutout/gel/probe/light physics and
SDK-native EXR sequence replay. The original plate is never rewarped."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_rig_reference import authored as rig_shot,oracle as rig_oracle,MASK
from scene_registered_probe_reference import probe_file,map_values,directions
from scene_registered_texture_reference import reviewed_tiff,data
from scene_registered_cutout_reference import uv_quad,matrix
from scene_registered_sequence_reference import Kimo,KimoError,sha,fname,write_sequence,read,request,plate_pixels,verify_package,FIRST,N,D,mat
C='render_scene3d_registered_composite_sequence'
REG='per_frame_frozen_brown_conrady'

def calibration(w,h,focal=None,neutral=False):
    focal=h if focal is None else focal
    return dict(width=w,height=h,focal_px=float(focal),cx_px=w*.5 if neutral else .55*w,
        cy_px=h*.5 if neutral else .445*h,k1=0. if neutral else .21,k2=0. if neutral else .036,
        p1=0. if neutral else .021,p2=0. if neutral else -.017,certified_radius=1.55)

def forward(l,ideal):
    c=np.array([l['cx_px'],l['cy_px']]);f=l['focal_px'];x,y=np.moveaxis((ideal-c)/f,-1,0)
    r=x*x+y*y;k=1+l['k1']*r+l['k2']*r*r
    return c+f*np.stack([x*k+2*l['p1']*x*y+l['p2']*(3*x*x+y*y),
                          y*k+l['p1']*(x*x+3*y*y)+2*l['p2']*x*y],-1)

def inverse(l,target):
    """Numerical central-difference Newton in pixel coordinates, independent
    of the native analytic Jacobian, line search and certificate."""
    p=np.asarray(target,dtype=float).copy();target=p.copy();step=1e-4
    for _ in range(48):
        r=forward(l,p)-target
        if np.max(abs(r))<2e-12:return p
        u=np.array([step,0]);v=np.array([0,step])
        J=np.stack([(forward(l,p+u)-forward(l,p-u))/(2*step),
                    (forward(l,p+v)-forward(l,p-v))/(2*step)],axis=-1)
        p-=np.linalg.solve(J,r[...,None])[...,0]
    assert np.max(abs(forward(l,p)-target))<1e-10
    return p

def lattice(l,grid):
    h,w=l['height'],l['width'];y,x,vs,us=np.indices((h,w,grid,grid))
    p=np.stack([x+(us+.5)/grid,y+(vs+.5)/grid],-1);q=inverse(l,p)
    assert np.max(abs(forward(l,q)-p))<1e-10
    xy=(q-[l['cx_px'],l['cy_px']])/l['focal_px']
    # Entire inverse numerically differentiated, no native Jacobian
    # formulas participate. Columns correspond to full distorted pixels.
    e=.0002
    dx=(inverse(l,p+[e,0])-inverse(l,p-[e,0]))/(2*e*l['focal_px'])
    dy=(inverse(l,p+[0,e])-inverse(l,p-[0,e]))/(2*e*l['focal_px'])
    return np.concatenate([xy,np.ones(xy.shape[:-1]+(1,))],-1),dx,dy,p

def apply(a,l):
    a=dict(a,registration=REG,calibrated_lens=l)
    return a

def texture_fixture(out):
    y,x=np.mgrid[:64,:64]
    q=np.stack([(x*10101+y*5003+(x*y*361))%65536,(y*15611+x*4001+9000)%65536,((x+1)*(y+3)*2531)%65536],-1).astype('u2')
    t=dict(offset=[.17,-.11],scale=[1.25,-1.4],rotation_deg=17.)
    m=reviewed_tiff(out/'fine-colored-textile.tiff',q,dict(kind='color',gamut_id=0,transfer='linear'),t)
    return m,q,t

def tr_uv(p,t,translation=True):
    a=np.deg2rad(t['rotation_deg']);matrix=np.array([[np.cos(a),np.sin(a)],[-np.sin(a),np.cos(a)]])
    return (p*np.array(t['scale']))@matrix + (t['offset'] if translation else 0.)

def mip_chain(values):
    images=[data(values)]
    while images[-1].shape[0]>1:
        p=images[-1];h,w=p.shape[:2]
        # Powers of two: independently weighted four equal-area texels.
        images.append(p.reshape(h//2,2,w//2,2,3).mean(axis=(1,3)).astype('f4').astype(float))
    return images

def level(image,uv):
    h,w=image.shape[:2];p=uv*[w,h]-.5;ij=np.floor(p).astype(int);d=p-ij
    x,y=np.moveaxis(ij,-1,0);a,b=np.moveaxis(d[...,None],-2,0)
    def get(i,j):return image[j%h,np.clip(i,0,w-1)]
    return (get(x,y)*(1-a)+get(x+1,y)*a)*(1-b)+(get(x,y+1)*(1-a)+get(x+1,y+1)*a)*b

def texture_oracle(plate,l,values,transform,grid,wrong=False):
    rays,dx,dy,_=lattice(l,grid);pos=rays[...,:2]*2.5
    bounds=[-1.625,1.625,-1.25,1.25];size=np.array([3.25,2.5])
    uv=(pos-[bounds[0],bounds[2]])/size
    inside=np.all((uv>=0)&(uv<=1),axis=-1);mapped=tr_uv(uv,transform)
    if wrong:
        dx=np.broadcast_to([1/l['focal_px'],0.],dx.shape);dy=np.broadcast_to([0.,1/l['focal_px']],dy.shape)
    fx=tr_uv(dx*2.5/size/grid,transform,False)*64.;fy=tr_uv(dy*2.5/size/grid,transform,False)*64.
    rho=np.maximum(np.linalg.norm(fx,axis=-1),np.linalg.norm(fy,axis=-1));mips=mip_chain(values)
    lod=np.clip(np.log2(np.maximum(rho,1.)),0,len(mips)-1);lo=np.floor(lod).astype(int)
    color=np.zeros(uv.shape[:-1]+(3,))
    for i,im in enumerate(mips):
        amount=np.maximum(1.-abs(lod-i),0.)
        color+=level(im,mapped)*amount[...,None]
    resolved=np.where(inside[...,None],color,plate[:,:,None,None,:3]).mean(axis=(2,3))
    ans=plate.copy();ans[...,:3]=np.where(np.any(inside,axis=(2,3))[...,None],resolved,plate[...,:3])
    return ans,int(inside.sum()),float(lod.min()),float(lod.max())

def run(exe,out):
    out.mkdir(exist_ok=False,parents=True)
    maps=[reviewed_tiff(out/'cutout.tiff',np.repeat((MASK.astype('u2')*65535)[...,None],3,-1),dict(kind='data'))]
    values=map_values();probe=probe_file(out/'dome.exr',values,8,-18.);beams=directions(values,8,-18.)
    plates=[plate_pixels(FIRST+i,24,16) for i in range(3)]
    source=out/'reviewed-original-distorted';m,dg=write_sequence(source,plates);l=calibration(24,16)
    previous=rig_shot(source,dg,out/'pinhole',maps,probe);a=apply(dict(previous,output_dir=str(out/'calibrated')),l)
    rays,_,_,pixels=lattice(l,2)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,independent_frames=[],refusals={},calibration=l)
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);images,replay=verify_package(k,r,out/'calibrated',plates,m)
        assert replay['timeline_exact_bit_words']==4608 and r['registration']==REG
        st=r['calibrated_lens_stats']
        assert st['subpixel_samples']==st['stored_samples']==24*16*4 and st['max_inverse_error_bound_px']<=1e-7
        assert st['geometry_evaluations']>st['stored_samples'] and not st['exact_centered_neutral_legacy_rays']
        prov=json.loads((out/'calibrated'/'provenance.json').read_text())
        assert prov['calibrated_lens']==l and prov['calibrated_lens_stats']==st
        for i,image in enumerate(images):
            f=FIRST+i;want,counts=rig_oracle(f,plates[i],beams,calibrated_rays=rays)
            np.testing.assert_allclose(image,want,atol=1.5e-6,rtol=0)
            frame=r['frame_stats'][i]['stats']
            assert counts['foreground']==frame['foreground_subsamples'] and counts['foreground_blocks']==frame['foreground_blocked_rays'] and counts['receiver_blocks']==frame['receiver_blocked_rays'],(counts,frame)
            # Original photo lies in the original pixel raster; no full-image
            # transformation may alter uncovered words.
            unchanged=np.all(want.view('u4')==plates[i].view('u4'),axis=-1)
            np.testing.assert_array_equal(image[unchanged].view('u4'),plates[i][unchanged].view('u4'))
            with exr.File(str(out/'calibrated'/fname(f))) as file:assert 'Brown-Conrady' in file.header()['comments']
            wrong=rig_oracle(f,plates[i],beams)[0]
            report['independent_frames'].append(dict(frame=f,max_abs=float(np.max(abs(image.astype(float)-want))),exact_words=int((image.view('u4')==want.view('u4')).sum()),
                pinhole_wrong_max_abs=float(np.max(abs(image.astype(float)-wrong))),untouched_original_pixels=int(unchanged.sum()),
                independent_counts=counts,native_stats=frame))
        assert max(f['pinhole_wrong_max_abs'] for f in report['independent_frames'])>.1
        report['timeline']=replay;report['calibration_stats']=st
        # Exact centered-zero-lens must preserve old native FLOAT32 words,
        # including signed zeros, cutouts, deformed rigs, RGB optical sheets.
        k.call(C,**previous);neutral=apply(dict(previous,output_dir=str(out/'neutral-calibrated')),calibration(24,16,neutral=True))
        nr=k.call(C,**neutral)
        assert nr['calibrated_lens_stats']['exact_centered_neutral_legacy_rays'] and nr['calibrated_lens_stats']['stored_samples']==0
        for f in range(FIRST,FIRST+3):np.testing.assert_array_equal(read(out/'pinhole'/fname(f)).view('u4'),read(out/'neutral-calibrated'/fname(f)).view('u4'))
        report['neutral_previous_exact_words']=4608

        # A warped-and-warped-back copy can look identical but corrupt
        # untouched pixels. Exercise a whole photographic raster with signed
        # zero, dark values, negatives and HDR, through a non-neutral lens.
        untouched=[p.copy() for p in plates]
        for plate in untouched:
            plate[0,0,:3]=[-0.,np.finfo('f4').tiny,-1e-32]
            plate[1,1,:3]=[50000.,-5.,.00015]
        no_src=out/'no-overlap-original';no_manifest,no_digest=write_sequence(no_src,untouched)
        no=request(no_src,no_digest,out/'no-overlap')
        no['animation']={};no['scene']['nodes'][0]['world']=matrix(100.,100.,2.)
        no['scene']['lights']=[];no['options']['ambient_irradiance']=[1.]*3
        no_result=k.call(C,**apply(no,l))
        exact_original_words=0;signed_zeros=0
        for i,plate in enumerate(untouched):
            n=read(out/'no-overlap'/fname(FIRST+i),FIRST+i)
            np.testing.assert_array_equal(n.view('u4'),plate.view('u4'))
            signed_zeros+=int(np.signbit(n[n==0]).sum())
            exact_original_words+=int(n.size)
            assert no_result['frame_stats'][i]['stats']['unchanged_pixels']==24*16
            assert sha(no_src/fname(FIRST+i))==no_manifest['frames'][i]['sha256']
        assert exact_original_words==4608 and signed_zeros==6
        report['nonneutral_original_exact_words']=exact_original_words
        report['nonneutral_original_signed_zeros']=signed_zeros

        # A cropped original may have its true optical center entirely off
        # the raster. The maximum here is below unity; a hard-coded 1 or
        # the global certificate bound is not the measured lattice maximum.
        cropped=dict(l,cx_px=-8.,cy_px=8.,k1=.4,k2=.05,p1=0.,p2=0.,certified_radius=2.3)
        _,ddx,ddy,_=lattice(cropped,2)
        actual_max=max(np.linalg.norm(ddx,axis=-1).max(),np.linalg.norm(ddy,axis=-1).max())*cropped['focal_px']
        cropped_dir=out/'off-raster-principal-point'
        rr=k.call(C,**apply(dict(no,output_dir=str(cropped_dir)),cropped))
        reported=rr['calibrated_lens_stats']['max_inverse_jacobian_column_norm_normalized']
        assert actual_max<.95 and abs(actual_max-reported)<2e-7
        for i,plate in enumerate(untouched):
            np.testing.assert_array_equal(read(cropped_dir/fname(FIRST+i)).view('u4'),plate.view('u4'))
        report['off_raster_principal_point']=dict(numerical_maximum=float(actual_max),native_maximum=reported)

        # Isolate geometric inverse derivative driving actual mip LOD.
        tex,q,transform=texture_fixture(out)
        plate=plate_pixels(FIRST,32,24);src=out/'texture-source';_,h=write_sequence(src,[plate])
        b=request(src,h,out/'native-lens-texture');b['animation']={};b['scene']['lights']=[]
        b['scene']['sources']=[uv_quad((-1.625,1.625,-1.25,1.25))]
        b['scene']['nodes']=[dict(source=0,material=0,world=matrix(0,0,2.5))]
        b['scene']['materials']=[dict(mat(),albedo=[1.]*3,metallic=0.,base=dict(image=0,wrap_s='clamp',wrap_t='repeat',linear=True))]
        b['options']['ambient_irradiance']=[math.pi]*3;b['options']['pixel_grid']=2
        b['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1);b['reviewed_textures']=[tex]
        lb=calibration(32,24);b=apply(b,lb)
        rr=k.call(C,**b);native=read(out/'native-lens-texture'/fname(FIRST));want,hits,lo,hi=texture_oracle(plate,lb,q,transform,2)
        np.testing.assert_allclose(native,want,rtol=0.,atol=1.5e-6)
        assert rr['frame_stats'][0]['stats']['textured_subsamples']==hits and hi-lo>.1
        wrong=texture_oracle(plate,lb,q,transform,2,True)[0]
        err=float(np.max(abs(native.astype(float)-want)));bad=float(np.max(abs(native.astype(float)-wrong)))
        assert bad>.005
        report['inverse_jacobian_texture']=dict(max_abs=err,exact_words=int((native.view('u4')==want.view('u4')).sum()),actual_texture_subsamples=hits,
            minimum_independent_lod=lo,maximum_independent_lod=hi,wrong_pinhole_derivative_max_abs=bad)

        def fail(name,q,needle):
            target=out/f'refused-{name}';q=dict(q,output_dir=str(target))
            try:k.call(C,**q)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not target.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b.pop('calibrated_lens');fail('missing-calibration',b,'explicit calibrated_lens')
        b=copy.deepcopy(a);b['registration']='per_frame_frozen_pinhole';fail('pinhole-conflict',b,'forbids')
        b=copy.deepcopy(a);b['calibrated_lens']['height']-=1;fail('raster-mismatch',b,'raster')
        b=copy.deepcopy(a);b['calibrated_lens']['focal_px']*=1.01;fail('focal-mismatch',b,'focal_length')
        b=copy.deepcopy(a);b['calibrated_lens']['certified_radius']=.25;fail('uncovered-disk',b,'disk')
        b=copy.deepcopy(a);b['calibrated_lens'].update(k1=-1.,k2=0.);fail('folded',b,'fold')
        b=copy.deepcopy(a);b['calibrated_lens']['k3']=.02;fail('unsupported-coeff',b,'unknown field')
        b=copy.deepcopy(a);b['calibrated_lens']['p1']=.25;fail('bad-tangential',b,'bounded explicit calibration')
        b=copy.deepcopy(a);b['calibrated_lens']['k1']=-1.;b['reviewed_environment']['sha256']='0'*64;fail('cert-before-original-probe',b,'fold')
        # Low-content high spatial count is refused by the lattice budget
        # before opening the photographed image payload.
        huge=np.ones((600,900,4),'f4');src=out/'lattice-overbudget-source';_,h=write_sequence(src,[huge])
        b=request(src,h,out/'overbudget');b['animation']={};b['scene']['nodes']=[];b['scene']['lights']=[]
        b['options']['pixel_grid']=4;b['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
        b=apply(b,calibration(900,600));fail('lattice-budget',b,'8388608 subpixel')
        assert all(sha(source/row['file'])==row['sha256'] for row in m['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

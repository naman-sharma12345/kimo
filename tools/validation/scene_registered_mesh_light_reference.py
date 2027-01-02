#!/usr/bin/env python3
"""Independent continuous radiometry and actual world finite geometric mesh
light, SDK-native photograph, virtual GGX, shutter and strict refusals."""
import argparse,copy,json,math,os
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_mesh_light_reference_helpers import *


def continuous(p,receiver,radiance,n):
    x0,x1,y0,y1,z=patch_values(p)
    x=x0+(x1-x0)*(np.arange(n)+.5)/n
    y=y0+(y1-y0)*(np.arange(n)+.5)/n
    d=receiver[2]-z;r2=(x[None,:]-receiver[0])**2+(y[:,None]-receiver[1])**2+d*d
    # Opposed parallel emitter/receiver actual projected cosines both d/r.
    return np.array(radiance)*((x1-x0)*(y1-y0))*float(np.mean(d*d/(r2*r2)))


def one(out,name,patches,w=1,h=1,n=8,light=False,rho=RHO):
    p=plate_values(FIRST,w,h);src=out/(name+'-source');m,d=write_sequence(src,[p],first=FIRST,rate=RATE)
    a=authored(src,d,out/name,w,h,patches,n=n,grid=1,calibrated=False,light=light)
    a['options']['reflectance_rgb']=list(rho)
    return a,p,m


def draw(k,a):
    r=k.call(C,**a)
    m=json.loads((Path(a['plate_directory'])/'manifest.json').read_text())
    pics=[read(Path(a['output_dir'])/fname(row['frame']),row['frame'],RATE) for row in m['frames']]
    assert r['source_snapshot_sha_verified'] and r['output_words_reopened_verified']
    return r,pics


def run(exe,out):
    out.mkdir(exist_ok=False,parents=True);report=dict(binary_sha256=sha(exe),sdk=exr.__version__)
    with Kimo(exe=str(exe),timeout=300.) as k:
        # Independent dense continuous rectangle integral at center, finite
        # triangle sample convergence, receiver differs from point light.
        ps=[((.83,1.31,-.43,.17,2.08),1,'emitter',0)]
        a,base,m=one(out,'continuous-32',ps,w=17,h=17,n=32)
        r,pic=draw(k,a);pic=pic[0];p0=np.array([0.,0.,PHOTO_Z])
        truth=continuous(ps[0][0],p0,EMISSION[0],1024)*RHO/math.pi
        coarse_truth=continuous(ps[0][0],p0,EMISSION[0],512)*RHO/math.pi
        assert np.max(abs(truth/coarse_truth-1))<2e-6
        actual=pic[8,8,:3].astype(float)-base[8,8,:3]
        error=float(np.max(abs(actual/truth-1)));assert error<.001
        independent=verify_frames(a,[pic],[base],r,ps)
        # A centroid point surrogate is NOT the physical finite source.
        x0,x1,y0,y1,z=patch_values(ps[0][0]);d=np.array([(x0+x1)/2,(y0+y1)/2,z])-p0
        square=float(d@d);cos=abs(d[2])/math.sqrt(square)
        point=RHO/math.pi*EMISSION[0]*(x1-x0)*(y1-y0)*cos*cos/square
        assert np.max(abs(point/truth-1))>.001
        orders=[]
        for n in (2,4,8,16,32):
            if n==32:q,rr=pic,r
            else:
                b=copy.deepcopy(a);b['mesh_emitters'][0]['subdivisions']=n;b['output_dir']=str(out/f'continuous-{n}')
                rr,pp=draw(k,b);q=pp[0]
            err=float(np.max(abs((q[8,8,:3].astype(float)-base[8,8,:3])/truth-1)))
            orders.append(dict(subdivisions=n,max_relative_error=err))
        assert orders[-1]['max_relative_error']<orders[0]['max_relative_error']
        report['continuous']=dict(independent_continuous_addition_rgb=truth.tolist(),actual_addition_rgb=actual.tolist(),max_relative_error=error,
            wrong_point_max_relative_error=float(np.max(abs(point/truth-1))),convergence=orders,actual_native=independent)
        # A finite receiver and actual blocked endpoints: a real holdout in
        # the segment kills 128 emitter connections; farther geometry must
        # not affect the held photo at all.
        finite=[((.8,1.2,-.2,.2,2.),1,'emitter',0)]
        blocker=((.35,.65,-.16,.16,3.6),-1,'holdout',3)
        beyond=((.95,1.60,-.32,.32,1.1),-1,'holdout',3)
        results={}
        for name,sh in [('finite-lit',finite),('finite-blocked',finite+[blocker]),('finite-beyond',finite+[beyond])]:
            q,p,m=one(out,name,sh);rr,pp=draw(k,q)
            metrics=verify_frames(q,pp,[p],rr,sh)
            results[name]=(q,p,pp[0],rr,metrics)
        lit=results['finite-lit'];blocked=results['finite-blocked'];far=results['finite-beyond']
        np.testing.assert_array_equal(blocked[2].view('u4'),blocked[1].view('u4'))
        np.testing.assert_array_equal(far[2].view('u4'),lit[2].view('u4'))
        st=blocked[3]['frame_stats'][0]['stats']['photo_mesh'];assert st['shadow_rays']==st['blocked_rays']==128
        wrong,_,_=oracle(far[0],far[1],finite+[beyond],infinite=True)
        wrong_error=float(np.max(abs(wrong.astype(float)-far[2])));assert wrong_error>.01
        report['finite_visibility']=dict(blocked_rays=128,incorrect_infinite_segment_max_abs=wrong_error,records={k:v[4] for k,v in results.items()})
        # The base photographed light is held unchanged, not multiplied by
        # shadow ratio or illuminated by ordinary authored CGI direct lights.
        q=copy.deepcopy(lit[0]);q['scene']['lights']=[dict(kind='directional',travel_direction=[0,0,1],radiance=[100.,200.,300.])]
        q['output_dir']=str(out/'ordinary-baseline-invariant');rr,pp=draw(k,q)
        np.testing.assert_array_equal(pp[0].view('u4'),lit[2].view('u4'))
        q=copy.deepcopy(lit[0]);q['options']['reflectance_rgb']=[0.,0.,0.];q['output_dir']=str(out/'black-receiver')
        rr,pp=draw(k,q);np.testing.assert_array_equal(pp[0].view('u4'),lit[1].view('u4'))
        zero=copy.deepcopy(lit[0]);zero['mesh_emitters'][0]['radiance']=[0.,0.,0.];zero['output_dir']=str(out/'zero-emitter')
        rr,pp=draw(k,zero);np.testing.assert_array_equal(pp[0].view('u4'),lit[1].view('u4'))
        report['neutral_controls']=dict(baseline_exact_words=int(lit[2].size),zero_mesh_exact_words=int(lit[2].size),black_reflectance_exact_words=int(lit[2].size))
        # Mixed geometric photo receiver, real holdout, black opaque emitter
        # backside, direct visible emissive front, ordinary GGX and actual
        # directional baseline on CG, plus calibrated original raster.
        w,h=40,24;plates=[plate_values(f,w,h) for f in range(FIRST,FIRST+2)]
        src=out/'reviewed-mixed';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
        b=authored(src,digest,out/'native-mixed',w,h,n=8,grid=2)
        rr=k.call(C,**b);pics,replay=verify_package(k,rr,out/'native-mixed',plates,manifest,first=FIRST,rate=RATE)
        records=verify_frames(b,pics,plates,rr)
        st=records[0]['native']
        for name in ('ordinary_cg_subsamples','visible_mesh_emitter_subsamples','black_opaque_emitter_backface_subsamples','real_holdout_subsamples','photo_lit_subsamples','cg_mesh_shadow_rays'):
            assert st[name]>0,name
        assert st['photo_mesh']['blocked_rays']>0
        report['mixed']=records;report['mixed_timeline']=replay
        # Actual native editable rigid emitter motion sampled at exact
        # fractional exposure times; photographic frame never reconstructed.
        times=[(4*f+j)/100. for f in range(FIRST,FIRST+2) for j in (-1,1)]
        moves=[[-.24,.04,0.],[-.08,.04,0.],[.08,-.03,0.],[.23,-.03,0.]]
        motion=[ [{0:moves[2*i]}, {0:moves[2*i+1]}] for i in range(2)]
        z=copy.deepcopy(b);z['output_dir']=str(out/'native-moving')
        z['options']['pixel_grid']=1;z['shutter']=dict(open_offset=-1,close_offset=1,denominator=2,samples=2)
        z['animation']={'nodes':[dict(node=0,translation=dict(times=times,values=moves))]}
        rr,pp=draw(k,z);report['moving']=verify_frames(z,pp,plates,rr,motions=motion)
        for i,f in enumerate(rr['frame_plan']):assert f['tap_times_seconds']==times[2*i:2*i+2]
        # Real photographic holdout has exact-depth priority over actual
        # inserted emissive geometry, independent of scene node order.
        ties=[((-.30,.30,-.30,.30,2.),-1,'emitter',0),
              ((-.25,.25,-.25,.25,2.),-1,'holdout',3)]
        q,p,_=one(out,'real-wins-exact-tie',ties)
        rr,pp=draw(k,q)
        np.testing.assert_array_equal(pp[0].view('u4'),p.view('u4'))
        assert rr['frame_stats'][0]['stats']['real_holdout_subsamples']==1
        report['real_exact_depth_tie_words']=int(p.size)
        # Ordinary one-sided geometry also physically occludes its dark
        # backside; don't show an original photo through an opaque card.
        back_scene=finite+[((-.18,.18,-.16,.16,3.),1,'cg',2)]
        q,p,_=one(out,'ordinary-opaque-back',back_scene)
        q['scene']['materials'][2]['double_sided']=False
        rr,pp=draw(k,q)
        assert np.array_equal(pp[0][0,0],np.array([0.,0.,0.,1.],'f4'))
        assert rr['frame_stats'][0]['stats']['black_opaque_cg_backface_subsamples']==1
        report['ordinary_opaque_backface_exact_black']=True
        # Native refusals leave no staged publication, with known old
        # destination and original manifest preserved.
        refusals={}
        def reject(name,q,contains=''):
            if name not in ('negative-radiance-plate',):
                q=copy.deepcopy(q)
            q['output_dir']=str(out/('refuse-'+name))
            try:k.call(C,**q)
            except KimoError as e:
                if contains:assert contains in str(e),(name,str(e))
                assert not Path(q['output_dir']).exists();refusals[name]=str(e).splitlines()[0]
            else:raise AssertionError(name+' unexpectedly accepted')
        near=[((.01,.42,-.2,.2,PHOTO_Z-.01),1,'emitter',0)]
        q,_,_=one(out,'near-input',near,n=1);reject('near-field',q,'receiver too close')
        behind=[((.8,1.2,-.2,.2,PHOTO_Z+.1),1,'emitter',0)]
        q,_,_=one(out,'behind-input',behind);reject('behind-receiver',q,'behind known photo receiver')
        q,_,_=one(out,'behind-ordinary-input',finite+[((-.18,.18,-.16,.16,PHOTO_Z+.1),-1,'cg',2)])
        reject('ordinary-behind-receiver',q,'behind known photo receiver')
        q=copy.deepcopy(b);q['mesh_emitters'][0]['radiance'][0]=-1.;reject('negative-emission',q)
        q=copy.deepcopy(b);q['options']['reflectance_rgb'][0]=1.1;reject('invalid-reflectance',q)
        q=copy.deepcopy(b);q['options']['photo_light_contract']='guessed_baseline';reject('unknown-baseline',q)
        q=copy.deepcopy(b);q['scene']['materials'][0]['double_sided']=True;reject('two-sided-emission',q,'one-sided')
        q=copy.deepcopy(b);q['mesh_emitters'][0]['subdivisions']=32;q['mesh_emitters'][1]['subdivisions']=32
        q['scene']['nodes'].extend([copy.deepcopy(q['scene']['nodes'][0]) for _ in range(5)])
        reject('emitter-sample-budget',q,'max8192')
        q=copy.deepcopy(b);q['animation']={'nodes':[dict(node=4,translation=dict(times=[0.],values=[[0,0,0]]))]};reject('moving-real-holdout',q,'static double-sided')
        q=copy.deepcopy(b);q['reviewed_environment']={};reject('unsupported-transport',q)
        neg=np.ones((1,1,4),'f4');neg[0,0,0]=-.1;ns=out/'negative-source';_,nd=write_sequence(ns,[neg],first=FIRST,rate=RATE)
        q=authored(ns,nd,out/'negative-unused',1,1,finite,n=8,grid=1,calibrated=False,light=False);reject('negative-radiance-plate',q,'nonnegative radiance')
        q=copy.deepcopy(b);before=(out/'native-mixed'/'manifest.json').read_bytes()
        try:k.call(C,**q)
        except KimoError:pass
        else:raise AssertionError('previous output replaced')
        assert before==(out/'native-mixed'/'manifest.json').read_bytes()
        # Same reviewed original name/size/mtime, different bytes. The
        # immutable snapshot must refuse before picture decode/publication.
        original=src/manifest['frames'][0]['file'];old_bytes=original.read_bytes();meta=original.stat()
        altered=bytearray(old_bytes);altered[-1]^=1
        original.write_bytes(altered);os.utime(original,ns=(meta.st_atime_ns,meta.st_mtime_ns))
        try:reject('same-stat-stale-photo',b)
        finally:original.write_bytes(old_bytes);os.utime(original,ns=(meta.st_atime_ns,meta.st_mtime_ns))
        # Isolate the conservative shot ray budget before any photo decode.
        q=copy.deepcopy(b);q['output_dir']=str(out/'refuse-shot-ray-budget')
        k.call('set_limits',max_samples=100)
        try:
            try:k.call(C,**q)
            except KimoError as e:
                assert 'planned camera/light rays' in str(e),str(e)
                assert not Path(q['output_dir']).exists();refusals['shot-ray-budget']=str(e).splitlines()[0]
            else:raise AssertionError('ray budget passed')
        finally:k.call('set_limits',max_samples=None)
        report['refusals']=refusals
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

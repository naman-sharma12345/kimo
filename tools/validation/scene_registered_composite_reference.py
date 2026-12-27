#!/usr/bin/env python3
"""Official OpenEXR SDK witness of native sample-correlated CG+plate integration.

An independently projected rectangular geometry scene gives complete per-sample
radiance and visibility. Compare the real native FLOAT32 picture both with
this analytic oracle and with a separate 4x native spatial sample lattice.
No camera or scene depth is inferred from image pixels.
"""
import argparse
import copy
import hashlib
import json
import math
import sys
from pathlib import Path

import numpy as np
import OpenEXR as exr

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'examples'))
from mcp_client import Kimo, KimoError

CHROMA = (.64, .33, .30, .60, .15, .06, .3127, .329)
AMBIENT = np.array([1., 2., .2])
ALBEDO = np.array([.6, .3, .1])
RADIANCE = np.array([5., 3., 7.])
LIGHT_TRAVEL = np.array([.1, .05, 1.])
RECT = (-1., .25, -1.25, 1.125)
QUAD_Z = 2.5
RECEIVER_Z = 4.5


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def quad(bounds):
    x0, x1, y0, y1 = bounds
    verts = [dict(position=[x,y,0.], normal=[0,0,-1], uv=[0,0], tangent=[1,0,0,-1])
             for x,y in [(x0,y0),(x1,y0),(x1,y1),(x0,y1)]]
    return dict(kind='stream', stream=dict(vertices=verts, indices=[[0,2,1],[0,3,2]]))


def mat():
    return dict(albedo=ALBEDO.tolist(), metallic=.2, roughness=.5,
                base=None, metal_rough=None, occlusion=None, normal=None,
                ao_strength=1., normal_scale=1., double_sided=False)


def world(z):
    return [[1,0,0,0],[0,1,0,0],[0,0,1,z],[0,0,0,1]]


def request(w=13,h=9,grid=4):
    scene = dict(sources=[quad(RECT)],
                 nodes=[dict(source=0,material=0,world=world(QUAD_Z))],
                 materials=[mat()],
                 lights=[dict(kind='directional',travel_direction=LIGHT_TRAVEL.tolist(),radiance=RADIANCE.tolist())],
                 camera=dict(eye=[.125,-.2,0.],pan=12.5,tilt=-8.,roll=17.,sensor_height=.85,focal_length=1.2,near=.1))
    options = dict(receiver=dict(center=[0,0,RECEIVER_Z],normal=[0,0,-1],u_axis=[1,0,0],half_size=[2.5,1.75]),
                   ambient_irradiance=AMBIENT.tolist(),pixel_grid=grid)
    return dict(scene=scene,options=options,width=w,height=h,gamut_id=0,reference_white_nits=100.)


def write_plate(path, a, **extra):
    hdr=dict(compression=exr.ZIP_COMPRESSION,chromaticities=CHROMA,
             whiteLuminance=100.,kimoAlphaMode='straight',colorInteropID='lin_rec709_scene')
    hdr.update(extra)
    exr.File(hdr,{c:np.ascontiguousarray(a[...,j]) for j,c in enumerate('RGBA')}).write(str(path))
    return dict(path=str(path),camera_registered=True,alpha_mode='straight')


def read(path, final=False):
    with exr.File(str(path),separate_channels=True) as f:
        channels=f.channels()
        assert set(channels)==set('RGBA') and all(c.pixels.dtype==np.float32 for c in channels.values())
        h=f.header()
        if final:
            assert h['kimoAlphaMode']=='straight' and h['pixelAspectRatio']==1.
            assert h['whiteLuminance']==100.
            np.testing.assert_allclose(h['chromaticities'], CHROMA,rtol=0.,atol=1e-6)
            assert 'Finished scene-linear opaque CG/plate picture' in h['comments']
        a=np.stack([channels[c].pixels.copy() for c in 'RGBA'],axis=-1)
    assert np.isfinite(a).all()
    return a


def source_pixels(w,h):
    y,x=np.mgrid[:h,:w]
    p=np.stack([3.+x*.125,-2.-y*.0625,.125+x*.25+y*.5,np.ones_like(x)],axis=-1).astype(np.float32)
    p[0,0,:3]=[-0.,-4.,8.]
    return p


def camera_matrix(camera):
    a,b,c=map(math.radians,(camera['pan'],camera['tilt'],camera['roll']))
    ca,sa,cb,sb,cc,sc=math.cos(a),math.sin(a),math.cos(b),math.sin(b),math.cos(c),math.sin(c)
    return np.array([[ca,0,sa],[0,1,0],[-sa,0,ca]]) @ np.array([[1,0,0],[0,cb,-sb],[0,sb,cb]]) @ np.array([[cc,-sc,0],[sc,cc,0],[0,0,1]])


def inside(p,bounds):
    return bounds[0]<=p[0]<=bounds[1] and bounds[2]<=p[1]<=bounds[3]


def brdf(dir):
    # Independent normalized light/view and explicit glTF-correlated GGX.
    # The authored geometry normal is exactly -Z. No native helper used.
    l = -LIGHT_TRAVEL / np.linalg.norm(LIGHT_TRAVEL)
    v = -dir / np.linalg.norm(dir)
    h = l+v
    h /= np.linalg.norm(h)
    nl,nv,nh,vh = -l[2],-v[2],-h[2],np.dot(v,h)
    a2=.5**4
    spec_dist=a2/(math.pi*(1+nh*nh*(a2-1))**2)
    vis=.5/(nl*math.sqrt(nv*nv*(1-a2)+a2)+nv*math.sqrt(nl*nl*(1-a2)+a2))
    f0=.04*.8+.2*ALBEDO
    fresnel=f0+(1-f0)*(1-vh)**5
    return AMBIENT*ALBEDO*.8/math.pi + RADIANCE*nl*(.8*(1-fresnel)*ALBEDO/math.pi+fresnel*spec_dist*vis)


def oracle(args,plate):
    camera=args['scene']['camera']
    w,h=args['width'],args['height']
    n=args['options']['pixel_grid']
    origin=np.array(camera['eye'])
    transform=camera_matrix(camera)
    focal=h*camera['focal_length']/camera['sensor_height']
    light_dir=-LIGHT_TRAVEL/np.linalg.norm(LIGHT_TRAVEL)
    near=camera['near']
    rec=args['options']['receiver']
    recz=rec['center'][2]
    rx,ry=rec['half_size']
    rec_bounds=(-rx,rx,-ry,ry)
    shade_ratio=AMBIENT/(AMBIENT+RADIANCE*(-light_dir[2]))
    expected=np.empty_like(plate)
    counters=dict(primary_rays=w*h*n*n,foreground_subsamples=0,receiver_subsamples=0,
                  outside_receiver_subsamples=0,receiver_holdout_subsamples=0,receiver_shadowed_subsamples=0,
                  foreground_shadow_rays=0,receiver_shadow_rays=0,receiver_blocked_rays=0,
                  unchanged_pixels=0,changed_pixels=0,unchanged_channel_words=0)
    mixture=0
    for y in range(h):
        for x in range(w):
            samples=[]
            ct=0
            untouched=np.ones(3,dtype=bool)
            for v in range(n):
                for u in range(n):
                    dir=transform@np.array([(x+(u+.5)/n-w/2)/focal,(y+(v+.5)/n-h/2)/focal,1.])
                    tz=(QUAD_Z-origin[2])/dir[2]
                    rp=(recz-origin[2])/dir[2]
                    qhit=tz>=near and inside(origin+tz*dir,RECT)
                    rhit=rp>=near and inside(origin+rp*dir,rec_bounds)
                    if qhit and (not rhit or tz<rp):
                        samples.append(brdf(dir))
                        counters['foreground_subsamples']+=1
                        counters['foreground_shadow_rays']+=1
                        ct+=1
                        untouched[:]=False
                    elif rhit:
                        counters['receiver_subsamples']+=1
                        counters['receiver_holdout_subsamples']+=int(qhit)
                        counters['receiver_shadow_rays']+=1
                        receiver=origin+rp*dir
                        t=(QUAD_Z-recz)/light_dir[2]
                        blocked=t>=0 and inside(receiver+t*light_dir,RECT)
                        ratio=shade_ratio if blocked else np.ones(3)
                        counters['receiver_blocked_rays']+=int(blocked)
                        counters['receiver_shadowed_subsamples']+=int(blocked)
                        samples.append(plate[y,x,:3].astype(float)*ratio)
                        untouched&=ratio==1.
                    else:
                        counters['outside_receiver_subsamples']+=1
                        samples.append(plate[y,x,:3].astype(float))
            mixture+=int(0<ct<n*n)
            expected[y,x,:3]=np.mean(samples,axis=0)
            expected[y,x,3]=1.
            expected[y,x,:3][untouched]=plate[y,x,:3][untouched]
            counters['unchanged_channel_words']+=int(untouched.sum())
            same=np.array_equal(expected[y,x].view('u4'),plate[y,x].view('u4'))
            counters['unchanged_pixels']+=int(same)
            counters['changed_pixels']+=int(not same)
    return expected,counters,mixture


def prove(exe,out):
    out.mkdir(parents=True,exist_ok=False)
    a=request()
    p=source_pixels(a['width'],a['height'])
    a['plate']=write_plate(out/'authored-registered.exr',p)
    input_hash=sha(Path(a['plate']['path']))
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,input_sha256=input_hash)
    with Kimo(exe=str(exe),timeout=180.) as k:
        def draw(name,args,tool='render_scene3d_registered_composite'):
            path=out/(name+'.exr')
            r=k.call(tool,**dict(args,path=str(path)))
            px=read(path,final=tool=='render_scene3d_registered_composite')
            report[name]=dict(sha256=sha(path),stats=r['stats'],center=px[px.shape[0]//2,px.shape[1]//2].tolist())
            return px

        actual=draw('joint-rotated',a)
        expected,counters,mixture=oracle(a,p)
        np.testing.assert_allclose(actual,expected,rtol=0.,atol=8e-7)
        assert np.array_equal(actual[...,3],p[...,3])
        stats=report['joint-rotated']['stats']
        for key,value in counters.items():
            assert stats[key]==value,(key,stats[key],value)
        assert mixture>0 and stats['receiver_blocked_rays']>0 and stats['foreground_subsamples']>0
        same=(expected.view('u4')==p.view('u4')).all(axis=-1)
        assert np.array_equal(actual[same].view('u4'),p[same].view('u4'))
        report['joint-rotated'].update(independent_max_abs=float(np.max(abs(actual.astype(float)-expected.astype(float)))),
             exact_oracle_words=int((actual.view('u4')==expected.view('u4')).sum()),
             total_words=actual.size,mixed_pixels=mixture,unchanged_plate_words=int(same.sum()*4))

        # Independent renderer calls at the spatial sample lattice (each fine
        # sample is fully opaque or uncovered, so before averaging OVER is exact).
        n=a['options']['pixel_grid'];w,h=a['width'],a['height']
        separate=copy.deepcopy(a);separate.pop('plate')
        fine=copy.deepcopy(separate);fine.update(width=w*n,height=h*n)
        fine['options']['pixel_grid']=1
        beauty=copy.deepcopy(fine);beauty['options'].pop('receiver')
        b=draw('fine-beauty',beauty,'render_scene3d_linear_beauty')
        t=draw('fine-transfer',fine,'render_scene3d_shadow_catcher')
        assert np.all((b[...,3]==0.)|(b[...,3]==1.))
        p_fine=np.repeat(np.repeat(p[...,:3],n,axis=0),n,axis=1).astype(float)
        joint=b[...,:3].astype(float)+(1-b[...,3:4].astype(float))*p_fine*t[...,:3].astype(float)
        fine_ref=joint.reshape(h,n,w,n,3).mean(axis=(1,3))
        err=float(np.max(abs(fine_ref-actual[...,:3])))
        assert err<2e-6,err
        # The old separate low-res OVER cannot preserve covariance of
        # foreground occupancy and the shadow ratio.
        old_beauty=copy.deepcopy(separate);old_beauty['options'].pop('receiver')
        bo=draw('resolved-beauty',old_beauty,'render_scene3d_linear_beauty')
        to=draw('resolved-transfer',separate,'render_scene3d_shadow_catcher')
        wrong=bo[...,:3].astype(float)+(1-bo[...,3:4].astype(float))*p[...,:3].astype(float)*to[...,:3].astype(float)
        diff=abs(wrong-actual[...,:3])
        assert diff.max()>.1
        report['joint-rotated'].update(native_fine_reference_max_abs=err,
             independent_resolve_max_abs_difference=float(diff.max()),
             independent_resolve_wrong_pixels=int(np.sum(np.any(diff>1e-5,axis=-1))))
        np.save(out/'independent-resolve-rgb.npy',wrong.astype(np.float32))

        # Nearer receiver holds out real previously visible CGI. Receiver
        # geometry is finite; analytic world depth/registration still applies.
        hold=copy.deepcopy(a)
        hold['options']['receiver']['center']=[0,0,1.5]
        actual_hold=draw('nearer-receiver',hold)
        expected_hold,counters_hold,_=oracle(hold,p)
        np.testing.assert_allclose(actual_hold,expected_hold,rtol=0.,atol=8e-7)
        st=report['nearer-receiver']['stats']
        for key,value in counters_hold.items():
            assert st[key]==value,(key,st[key],value)
        assert st['receiver_holdout_subsamples']>0
        report['nearer-receiver']['independent_max_abs']=float(np.max(abs(actual_hold.astype(float)-expected_hold.astype(float))))

        # Signed/HDR FLOAT32 original words, including negative zero, survive
        # when the plane is not hit and there is no foreground geometry.
        empty=copy.deepcopy(a);empty['scene']['nodes']=[]
        empty['options']['receiver']['half_size']=[.001,.001]
        untouched=draw('identity',empty)
        assert np.array_equal(untouched.view('u4'),p.view('u4'))

        # Actual finite point emitter connection through an off-camera quad.
        q=request(1,1,1)
        q['scene']['camera']=dict(eye=[0,0,0],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1)
        q['scene']['sources']=[quad((.25,.75,-.25,.25))]
        q['scene']['nodes'][0]['world']=world(3.)
        q['options']['receiver']['center']=[0,0,4.]
        q['options']['ambient_irradiance']=[1,2,3]
        q['scene']['lights']=[dict(kind='point',position=[1,0,2],intensity=[10,20,30],min_distance=.001)]
        small=np.array([[[4.,-2.,1.5,1.]]],np.float32)
        q['plate']=write_plate(out/'finite-input.exr',small)
        res=draw('finite-point',q)
        expect=small[0,0,:3].astype(float)/(1+10*2/(5**1.5))
        np.testing.assert_allclose(res[0,0,:3],expect,rtol=0.,atol=2e-7)
        assert report['finite-point']['stats']['receiver_blocked_rays']==1
        report['finite-point']['independent_max_abs']=float(np.max(abs(res[0,0,:3]-expect)))
        past=copy.deepcopy(q);past['scene']['nodes'][0]['world']=world(1.);past['scene']['nodes'][0]['world'][0][3]=1.
        assert np.array_equal(draw('beyond-emitter',past).view('u4'),small.view('u4'))

        area=copy.deepcopy(q);area['scene']['lights']=[]
        area['options']['area_lights']=[dict(center=[1,0,2],normal=[0,0,1],u_axis=[1,0,0],half_size=[.2,.2],radiance=[10,20,30],samples_per_axis=2)]
        res=draw('finite-area',area)
        integral=sum(.04*4/(x*x+y*y+4)**2 for x in [.9,1.1] for y in [-.1,.1])
        expect=small[0,0,:3].astype(float)/(1+10*integral)
        np.testing.assert_allclose(res[0,0,:3],expect,rtol=0.,atol=2e-7)
        assert report['finite-area']['stats']['receiver_blocked_rays']==4
        report['finite-area']['independent_max_abs']=float(np.max(abs(res[0,0,:3]-expect)))

        partial=p.copy();partial[0,0,3]=.999
        wrong_color=write_plate(out/'wrong-gamut.exr',p,chromaticities=(.708,.292,.170,.797,.131,.046,.3127,.329))
        wrong_projection=write_plate(out/'wrong-projection.exr',p,pixelAspectRatio=1.2)
        negatives={
            'nonopaque':dict(a,plate=write_plate(out/'partial.exr',partial)),
            'gamut':dict(a,plate=wrong_color),
            'projection':dict(a,plate=wrong_projection),
            'registration':dict(a,plate=dict(a['plate'],camera_registered=False)),
            'raster':dict(a,width=a['width']+1),
            'transport':dict(a,transport={'surfaces':[]}),
            'lens':dict(a,options=dict(a['options'],lens={'focus_distance':4.,'aperture_radius':1.,'samples':16})),
        }
        oversized=request(256,256,4)
        oversized['plate']=write_plate(out/'budget-input.exr',source_pixels(256,256))
        oversized['options']['area_lights']=[dict(area['options']['area_lights'][0],samples_per_axis=32)]
        negatives['ray-budget']=oversized
        # These are valid standard metadata fields, not malformed files.
        # The initial W24 native peer review reproduced their acceptance by
        # the inherited AuxBeauty path; only the new composite profile now
        # refuses such ambiguous camera/utility sources before decoding.
        for label,extra in [
            ('standard-near',{'near':.25}),
            ('standard-far',{'far':123.}),
            ('standard-hfov',{'fieldOfViewHorizontal':75.}),
            ('standard-vfov',{'fieldOfViewVertical':45.}),
            ('standard-keycode',{'keyCode':exr.KeyCode(1,2,3,4,0,4,64)}),
            ('utility-stmap',{'name':'STMap'}),
            ('utility-transfer',{'name':'shadow-transfer'}),
            ('utility-environment',{'name':'environment-radiance'}),
            ('utility-data',{'name':'data-aov'}),
            ('utility-display-master',{'name':'display-linear-master'}),
        ]:
            negatives[label]=dict(a,plate=write_plate(out/(label+'.exr'),p,**extra))
        report['refused']={}
        for name,req in negatives.items():
            try:
                draw('refused-'+name,req)
            except KimoError as e:
                assert not (out/('refused-'+name+'.exr')).exists()
                report['refused'][name]=str(e)
                if name=='ray-budget':assert 'planned camera/light rays' in str(e)
                if name.startswith('standard-'):assert 'unsupported embedded projection' in str(e)
                if name.startswith('utility-'):assert 'known utility or display-master' in str(e)
            else:
                raise AssertionError(name+' unexpectedly admitted')
        try:
            draw('joint-rotated',a)
        except KimoError as e:
            assert 'output exists' in str(e)
            assert sha(out/'joint-rotated.exr')==report['joint-rotated']['sha256']
        else:
            raise AssertionError('no-clobber failed')
        assert sha(Path(a['plate']['path']))==input_hash
    (out/'scene.json').write_text(json.dumps(a,indent=2)+'\n')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--exe',type=Path,required=True)
    p.add_argument('--out',type=Path,required=True)
    args=p.parse_args()
    prove(args.exe.resolve(),args.out.resolve())

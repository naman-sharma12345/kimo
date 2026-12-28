#!/usr/bin/env python3
"""Independent planar ray/UV/GGX/finite-light reference; actual native
registered cutout shot, official OpenEXR and tifffile SDK, exact timeline replay.
The oracle neither calls Kimo's intersection code nor decodes native mask output.
"""
import argparse
import copy
import json
import math
import os
from pathlib import Path
import numpy as np
import OpenEXR as exr
import tifffile
from scene_registered_texture_reference import reviewed_tiff, data, unit
from scene_registered_sequence_reference import (
    Kimo,KimoError,sha,fname,write_sequence,read,request,plate_pixels,
    verify_package,FIRST,N,D,quad,mat,
)

BOUNDS=[(-1.125,.875,-.75,.75),(-.875,1.125,-.625,.875),(-.5,1.125,-.875,.75),
        (-1.75,-.875,-.875,.875)]
ZS=[2.,2.75,3.375,.75]
MATERIALS=[0,1,2,0]
COLORS=[[.28,.61,.47],[.65,.27,.07],[.26,.31,.73]]
METALS=[.4,.6,.2]
ROUGHS=[.47,.53,.62]
AMBIENT=np.array([.55,.75,.29])
POINT=np.array([-.75,.0625,1.0625])
INTENSITY=np.array([2.4,1.7,3.2])
AREA_CENTER=np.array([.625,-.5,.625])
AREA_RAD=np.array([9.1,7.5,6.2])
AREA_HALF=np.array([.125,.1875])
AREA_CELLS=[AREA_CENTER+np.array([x,y,0.]) for y in [-.5*AREA_HALF[1],.5*AREA_HALF[1]] for x in [-.5*AREA_HALF[0],.5*AREA_HALF[0]]]
DIRECTION=unit([-.55,.07,-1.])
SLOTS=[dict(image=0,wrap_s='mirror',wrap_t='repeat',linear=True),
       dict(image=1,wrap_s='repeat',wrap_t='clamp',linear=False)]
CUTOFF=[.485,.6]
TRANSFORMS=[dict(offset=[.11,-.17],scale=[-1.25,1.3],rotation_deg=13),
            dict(offset=[.125,.25],scale=[1.2,-.75],rotation_deg=90)]


def uv_quad(bounds):
    q=quad(bounds)
    for v,uv in zip(q['stream']['vertices'],[[0,0],[1,0],[1,1],[0,1]]):
        v['uv']=uv
    return q


def grayscale(values):
    a=np.asarray(values,np.uint16)
    return np.repeat(a[...,None],3,axis=-1)


def maps_at(out):
    arr=[grayscale([[0,65535,12000,65535,0],[65000,8000,65535,0,62000],[0,54000,0,61000,0]]),
         grayscale([[65535,0,65535],[0,65535,21000],[65535,0,65535],[30000,65535,0]])]
    maps=[reviewed_tiff(out/f'mask-{i}.tiff',v,dict(kind='data'),TRANSFORMS[i]) for i,v in enumerate(arr)]
    return maps,arr


def matrix(x,y,z):
    return [[1,0,0,x],[0,1,0,y],[0,0,1,z],[0,0,0,1]]


def authored(source,digest,dest,maps):
    a=request(source,digest,dest)
    a['scene']['sources']=[uv_quad(b) for b in BOUNDS]
    a['scene']['nodes']=[dict(source=i,material=m,world=matrix(0,0,ZS[i])) for i,m in enumerate(MATERIALS)]
    a['scene']['materials']=[dict(mat(),albedo=c,metallic=m,roughness=r,double_sided=i<2)
                             for i,(c,m,r) in enumerate(zip(COLORS,METALS,ROUGHS))]
    a['scene']['lights']=[dict(kind='directional',travel_direction=[.55,-.07,1.],radiance=[1.5,2.,.8]),
                          dict(kind='point',position=POINT.tolist(),intensity=INTENSITY.tolist(),min_distance=.1)]
    times=[100*D/N,104*D/N]
    a['animation']['nodes']=[dict(node=0,translation=dict(times=times,values=[[-.25,.0625,2.],[.5,.0625,2.]])),
                             dict(node=1,translation=dict(times=times,values=[[.25,-.125,2.75],[-.25,-.125,2.75]]))]
    a['animation']['lights']=[dict(light=0,radiance=dict(times=times,values=[[1.5,2.,.8],[2.8,1.4,1.7]]))]
    a['options']['ambient_irradiance']=AMBIENT.tolist()
    a['options']['area_lights']=[dict(center=AREA_CENTER.tolist(),normal=[0,0,1],u_axis=[1,0,0],
                 half_size=AREA_HALF.tolist(),radiance=AREA_RAD.tolist(),samples_per_axis=2)]
    a['reviewed_textures']=copy.deepcopy(maps)
    a['cutout_materials']=[dict(material=i,slot=copy.deepcopy(SLOTS[i]),cutoff=CUTOFF[i]) for i in range(2)]
    return a


def wrap(i,n,mode):
    if mode=='clamp':return min(max(i,0),n-1)
    if mode=='repeat':return i%n
    j=i%(2*n)
    return j if j<n else 2*n-1-j


def contour(uv,index,arrays,mean=False):
    # Independently authored exact scalar base-level sampling. The TIFF
    # data is normalized to source FLOAT32 like the native stored texels.
    mask=arrays[index];h,w=mask.shape
    t=TRANSFORMS[index];s=SLOTS[index]
    angle=math.radians(t['rotation_deg']);x,y=np.asarray(uv)*t['scale']
    u=math.cos(angle)*x-math.sin(angle)*y+t['offset'][0]
    v=math.sin(angle)*x+math.cos(angle)*y+t['offset'][1]
    if mean:return float(mask.mean())>=CUTOFF[index]
    tx=u*w-.5;ty=v*h-.5
    tex=lambda i,j:mask[wrap(j,h,s['wrap_t']),wrap(i,w,s['wrap_s'])]
    if not s['linear']:
        k=tex(math.floor(tx+.5),math.floor(ty+.5))
    else:
        i=math.floor(tx);j=math.floor(ty);fx=tx-i;fy=ty-j
        k=(tex(i,j)*(1-fx)+tex(i+1,j)*fx)*(1-fy)+(tex(i,j+1)*(1-fx)+tex(i+1,j+1)*fx)*fy
    return k>=CUTOFF[index]


def rectangles(f):
    shifts=[(-.25+.75*f,.0625),(.25-.5*f,-.125),(0.,0.),(0.,0.)]
    result=[]
    for i,((x0,x1,y0,y1),(dx,dy)) in enumerate(zip(BOUNDS,shifts)):
        # Native world vertex representation is f32, explicitly modelled here
        # from the independently authored rectangle, never read from Kimo.
        b=np.array([x0+dx,x1+dx,y0+dy,y1+dy],np.float32).astype(float)
        result.append((i,b,ZS[i],MATERIALS[i]))
    return result


def intersect(origin,direction,rects,arrays,skip=None,limit=4e9,opaque=False,mean=False):
    hits=[]
    for index,(x0,x1,y0,y1),z,matid in rects:
        if index==skip or direction[2]==0:continue
        t=(z-origin[2])/direction[2]
        if t<0 or t>limit:continue
        p=origin+t*direction
        if not(x0<=p[0]<=x1 and y0<=p[1]<=y1):continue
        uv=[(p[0]-x0)/(x1-x0),(p[1]-y0)/(y1-y0)]
        if matid<2 and not opaque and not contour(uv,matid,arrays,mean):continue
        hits.append((t,index,p,matid))
    return min(hits,key=lambda h:(h[0],h[1])) if hits else None


def beams(p,radiance):
    yield DIRECTION,radiance,4e9
    d=POINT-p;dist=np.linalg.norm(d)
    yield d/dist,INTENSITY/max(.1,dist)**2,dist
    for pos in AREA_CELLS:
        d=pos-p;dist=np.linalg.norm(d);ld=d/dist
        # Actual one-sided rectangular emitter sample: emitted cosine and
        # area / distance², independent of the receiver cosine.
        yield ld,AREA_RAD*(AREA_HALF.prod())*(-ld[2])/dist**2,dist


def brdf(index,l,v):
    n=np.array([0.,0.,-1.]);a=np.array(COLORS[index]);m=METALS[index];rough=ROUGHS[index]
    h=unit(l+v);nl=-l[2];nv=-v[2];nh=-h[2];vh=np.dot(v,h)
    alpha2=rough**4
    fresnel=.04*(1-m)+a*m
    fresnel=fresnel+(1-fresnel)*(1-vh)**5
    d=alpha2/(math.pi*(1+nh*nh*(alpha2-1))**2)
    g=.5/(nl*math.sqrt(nv*nv*(1-alpha2)+alpha2)+nv*math.sqrt(nl*nl*(1-alpha2)+alpha2))
    return (1-m)*(1-fresnel)*a/math.pi+fresnel*d*g


def oracle(frame,plate,arrays,wrong=''):
    arrays=[data(a)[...,0] for a in arrays]
    h,w=plate.shape[:2];out=np.empty_like(plate)
    metrics=dict(foreground=0,foreground_blocks=0,receiver_blocks=0,off_camera_blockers=0,
                 point_blocks=0,area_blocks=0)
    for y in range(h):
        for x in range(w):
            s=np.zeros(3);unchanged=True
            for off in [-.375,-.125,.125,.375]:
                f=(frame+off-100)/4
                cx=-.177+.49*((frame-100)/4)
                origin=np.array([cx,0.,0.])
                rects=rectangles(f)
                rad=np.array([1.5,2.,.8])+f*np.array([1.3,-.6,.9])
                for vs in range(2):
                    for us in range(2):
                        ray=np.array([(x+(us+.5)/2-w/2)/h,(y+(vs+.5)/2-h/2)/h,1.])
                        v=unit(-ray)
                        hit=intersect(origin,ray,rects,arrays,limit=4.,mean=wrong=='mean')
                        if hit:
                            _,idx,p,matid=hit
                            metrics['foreground']+=1
                            unchanged=False
                            rgb=AMBIENT*np.array(COLORS[matid])*(1-METALS[matid])/math.pi
                        else:
                            p=origin+4*ray
                            total=AMBIENT.copy();visible=AMBIENT.copy()
                            idx=None
                        for j,(l,e,limit) in enumerate(beams(p,rad)):
                            nl=-l[2]
                            block=intersect(p,l,rects,arrays,skip=idx,
                                 limit=4e9 if wrong=='infinite' else limit,
                                 opaque=wrong=='opaque-shadow',mean=wrong=='mean')
                            if block:
                                metrics['foreground_blocks' if hit else 'receiver_blocks']+=1
                                metrics['off_camera_blockers']+=int(block[1]==3)
                                metrics['point_blocks']+=int(j==1)
                                metrics['area_blocks']+=int(j>=2)
                            if hit:
                                if not block:rgb+=e*nl*brdf(matid,l,v)
                            else:
                                total+=e*nl
                                if not block:visible+=e*nl
                        if hit:s+=rgb
                        else:
                            ratio=visible/total
                            unchanged&=bool(np.all(ratio==1))
                            s+=plate[y,x,:3]*ratio
            out[y,x,:3]=plate[y,x,:3] if unchanged else s/16.
            out[y,x,3]=1.
    return out,metrics


def run(exe,out,allow_preexisting_signed_zero=False):
    out.mkdir(exist_ok=False,parents=True)
    maps,arrays=maps_at(out)
    plates=[plate_pixels(f) for f in range(FIRST,FIRST+3)]
    source=out/'reviewed-plate'
    manifest,digest=write_sequence(source,plates)
    dest=out/'cutout-shot'
    a=authored(source,digest,dest,maps)
    report=dict(binary_sha256=sha(exe),exr_sdk=exr.__version__,tiff_sdk=tifffile.__version__,frames=[])
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call('render_scene3d_registered_composite_sequence',**a)
        images,timeline=verify_package(k,r,dest,plates,manifest)
        # Keep the signed-zero adversary visible. An untouched native
        # cutout picture preserves its original -0 B word; the older ordinary
        # timeline-associated export may normalize -0 to +0. Nothing else
        # may change, and all 3072 numeric values must replay exactly.
        assert timeline['timeline_exact_numeric_words']==3072
        zero_changes=[]
        for i,p in enumerate(images):
            replay=read(out/'cutout-shot-timeline-replay'/fname(7+i))
            diff=np.argwhere(p.view('u4')!=replay.view('u4'))
            for y,x,c in diff:
                assert (int(y),int(x),int(c))==(2,0,2)
                assert int(p[y,x,c].view('u4'))==0x80000000 and int(replay[y,x,c].view('u4'))==0
                zero_changes.append(dict(frame=101+i,pixel=[int(x),int(y)],channel='B',native='0x80000000',timeline='0x00000000'))
        assert timeline['timeline_exact_bit_words']==3072-len(zero_changes)
        report['timeline_signed_zero_adversary']=zero_changes
        if not allow_preexisting_signed_zero:
            assert not zero_changes, 'authoritative replay must preserve the original FLOAT32 signed-zero words'
        total_fetches=0
        for i,p in enumerate(images):
            want,metrics=oracle(FIRST+i,plates[i],arrays)
            st=r['frame_stats'][i]['stats'];c=st['cutout']
            np.testing.assert_allclose(p,want,atol=8e-7,rtol=0)
            assert st['foreground_subsamples']==metrics['foreground'],(st,metrics)
            assert st['foreground_blocked_rays']==metrics['foreground_blocks'],(st,metrics)
            assert st['receiver_blocked_rays']==metrics['receiver_blocks'],(st,metrics)
            assert c['validated_chart_triangles']==24
            assert all(c[q]['holes']>0 for q in ['primary','foreground_shadow','receiver_shadow']),c
            total_fetches+=c['charged_mask_texel_fetches']
            wrongs={mode:oracle(FIRST+i,plates[i],arrays,wrong=mode)[0] for mode in ['opaque-shadow','mean','infinite']}
            report['frames'].append(dict(frame=FIRST+i,max_abs=float(np.max(abs(p.astype(float)-want.astype(float)))),
                exact_words=int((p.view('u4')==want.view('u4')).sum()),total_words=p.size,
                wrong_max_abs={mode:float(np.max(abs(p.astype(float)-bad.astype(float)))) for mode,bad in wrongs.items()},
                oracle=metrics,native_stats=st))
        assert all(max(x['wrong_max_abs'][mode] for x in report['frames'])>.01 for mode in ['opaque-shadow','mean','infinite'])
        assert sum(x['oracle']['off_camera_blockers'] for x in report['frames'])>0
        assert sum(x['oracle']['point_blocks'] for x in report['frames'])>0
        assert sum(x['oracle']['area_blocks'] for x in report['frames'])>0
        assert total_fetches==r['cutout_stats']['charged_mask_texel_fetches']<=r['cutout_stats']['planned_mask_texel_fetches']
        report['timeline']=timeline;report['cutout_stats']=r['cutout_stats']
        prov=json.loads((dest/'provenance.json').read_text())
        assert prov['cutout_materials']==a['cutout_materials'] and prov['cutout_stats']==r['cutout_stats']
        assert 'reviewed-material-textures' not in json.dumps(prov)
        assert set(x.name for x in dest.iterdir())=={'manifest.json','provenance.json',*(fname(f) for f in range(101,104))}
        # All-one masks reproduce ordinary opaque route exactly; all-zero
        # masks reproduce the same shot with masked geometry physically absent.
        for bit in [0,65535]:
            b=copy.deepcopy(a);b['output_dir']=str(out/f'mask-{bit}')
            b['reviewed_textures']=[reviewed_tiff(out/f'constant-{bit}-{j}.tiff',np.full((1,1,3),bit,np.uint16),dict(kind='data')) for j in range(2)]
            z=k.call('render_scene3d_registered_composite_sequence',**b)
            ref=copy.deepcopy(a);ref.pop('cutout_materials');ref.pop('reviewed_textures');ref['output_dir']=str(out/f'ordinary-{bit}')
            if bit==0:
                ref['scene']['nodes']=[ref['scene']['nodes'][2]]
                ref['animation']['nodes']=[]
            q=k.call('render_scene3d_registered_composite_sequence',**ref)
            assert 'cutout_stats' not in q and 'texture_stats' not in q
            for f in range(101,104):
                p=read(Path(b['output_dir'])/fname(f),f);want=read(Path(ref['output_dir'])/fname(f),f)
                assert np.array_equal(p.view('u4'),want.view('u4'))
        report['constant_masks_exact_words']=6144

        # Equality must be SOLID. A zero/one two-texel map bilinear at exactly
        # u=.5 is exactly 0.5; nextafter(.5,+inf) is a hole.
        eq=reviewed_tiff(out/'exact-threshold.tiff',grayscale([[0,65535]]),dict(kind='data'))
        src=out/'threshold-source';_,dg=write_sequence(src,[np.ones((1,1,4),np.float32)])
        b=request(src,dg,out/'threshold-solid')
        b['scene']['sources']=[uv_quad((-1.,1.,-1.,1.))]
        b['scene']['lights']=[];b['scene']['materials'][0]['double_sided']=True
        b['animation']={};b['options']['ambient_irradiance']=[math.pi]*3;b['options']['pixel_grid']=1
        b['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
        b['reviewed_textures']=[eq];b['cutout_materials']=[dict(material=0,slot=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=True),cutoff=.5)]
        sr=k.call('render_scene3d_registered_composite_sequence',**b)
        solid=read(out/'threshold-solid'/fname(101),101)[0,0]
        assert np.array_equal(solid,np.array([.5,.5,.5,1.],np.float32))
        b['output_dir']=str(out/'threshold-hole');b['cutout_materials'][0]['cutoff']=math.nextafter(.5,1.)
        hr=k.call('render_scene3d_registered_composite_sequence',**b)
        hole=read(out/'threshold-hole'/fname(101),101)[0,0];assert np.array_equal(hole,np.ones(4,np.float32))
        assert sr['frame_stats'][0]['stats']['foreground_subsamples']==1 and hr['frame_stats'][0]['stats']['foreground_subsamples']==0
        report['exact_threshold']=dict(solid=solid.tolist(),nextafter_hole=hole.tolist())

        # Actual same-depth pass-through and nearer accepted surface on a
        # second primitive, independent of BVH draw order and no epsilon hop.
        b['output_dir']=str(out/'threshold-coplanar');b['scene']['materials'].append(dict(mat(),albedo=[.25,.5,.75]))
        b['scene']['nodes'].append(dict(source=0,material=1,world=matrix(0,0,2.)))
        cr=k.call('render_scene3d_registered_composite_sequence',**b)
        p=read(out/'threshold-coplanar'/fname(101),101)[0,0]
        assert np.array_equal(p,np.array([.25,.5,.75,1.],np.float32))
        b['output_dir']=str(out/'threshold-deeper');b['scene']['nodes'][1]['world']=matrix(0,0,3.)
        dr=k.call('render_scene3d_registered_composite_sequence',**b)
        assert np.array_equal(read(out/'threshold-deeper'/fname(101),101)[0,0],p)
        report['coplanar_and_deeper_solid_exact_words']=8

        refusals={}
        def fail(name,b,needle):
            target=out/f'refused-{name}';b=dict(b,output_dir=str(target))
            try:k.call('render_scene3d_registered_composite_sequence',**b)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not target.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                refusals[name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b.pop('reviewed_textures');fail('unreviewed',b,'reviewed_textures required')
        b=copy.deepcopy(a);b['cutout_materials'][0]['cutoff']=0.;fail('zero-cutoff',b,'cutoff')
        b=copy.deepcopy(a);b['cutout_materials'].append(copy.deepcopy(b['cutout_materials'][0]));fail('duplicate-material',b,'unique')
        b=copy.deepcopy(a);b['scene']['materials'][0]['double_sided']=False;fail('one-sided-card',b,'double_sided')
        b=copy.deepcopy(a);b['cutout_materials'][0]['slot']['image']=9;fail('missing-mask',b,'dedicated reviewed texture')
        b=copy.deepcopy(a);b['scene']['materials'][0]['occlusion']=dict(SLOTS[0]);fail('packed-pbr-mask',b,'not a PBR map')
        b=copy.deepcopy(a);b['reviewed_textures'][0]['domain']=dict(kind='color',gamut_id=0,transfer='linear');fail('color-mask',b,'raw-data grayscale')
        b=copy.deepcopy(a);b['reviewed_textures'][0]=reviewed_tiff(out/'non-gray.tiff',np.array([[[65535,0,65535]]],np.uint16),dict(kind='data'));fail('non-gray-mask',b,'channels must be equal')
        b=copy.deepcopy(a);b['reviewed_textures'][0]['sha256']='0'*64;fail('hash',b,'SHA256')
        b=copy.deepcopy(a);b['reviewed_textures'][0]=reviewed_tiff(out/'partial-alpha.tiff',np.array([[[65535,65535,65535,32768]]],np.uint16),dict(kind='data'),alpha=True);fail('fractional-alpha',b,'opaque alpha=1')
        b=copy.deepcopy(a)
        for v in b['scene']['sources'][3]['stream']['vertices']:v['uv']=[0,0]
        fail('offcamera-degenerate-chart',b,'nondegenerate authored UV')
        b=copy.deepcopy(a);b['reviewed_textures'].append(eq);fail('unused-reviewed-mask',b,'all bind')
        b=copy.deepcopy(a);b['options']['pixel_grid']=4;b['options']['area_lights'][0]['samples_per_axis']=32;fail('mask-fetch-budget',b,'cutout mask fetch budget')
        b=copy.deepcopy(a);b['registration']='inferred_camera';fail('unregistered',b,'explicitly register')
        path=Path(maps[0]['source_path']);original=path.read_bytes();stamp=path.stat()
        alt=reviewed_tiff(out/'valid-alt-mask.tiff',65535-arrays[0],dict(kind='data'),TRANSFORMS[0])
        replacement=Path(alt['source_path']).read_bytes();assert len(replacement)==len(original)
        path.write_bytes(replacement);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        try:
            fail('same-stat-mask-substitution',a,'SHA256')
            b=copy.deepcopy(a);b['reviewed_textures'][0]['sha256']=alt['sha256'];b['output_dir']=str(out/'re-reviewed-alternate')
            ar=k.call('render_scene3d_registered_composite_sequence',**b)
            changed=sum(int(np.any(read(out/'re-reviewed-alternate'/fname(101+i),101+i).view('u4')!=p.view('u4'),axis=-1).sum()) for i,p in enumerate(images))
            assert changed>50
            report['re_reviewed_mask_changed_pixels']=changed
        finally:
            path.write_bytes(original);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        assert all(sha(Path(m['source_path']))==m['sha256'] for m in maps)
        report['refused']=refusals
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    p.add_argument('--allow-preexisting-signed-zero',action='store_true',help='pre-fix investigation only; final verification requires every word exact')
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve(),a.allow_preexisting_signed_zero)

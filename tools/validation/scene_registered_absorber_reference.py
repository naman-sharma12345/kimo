#!/usr/bin/env python3
"""Independent finite-rectangle Beer–Lambert/GGX/receiver quadrature.
Official OpenEXR SDK word reads + real exposed native command, no shader mock.
"""
import argparse, copy, json, math
from pathlib import Path
import numpy as np
import OpenEXR as exr
import tifffile
from scene_registered_sequence_reference import Kimo,KimoError,sha,fname,write_sequence,read,request,plate_pixels,verify_package,FIRST,N,D,mat
from scene_registered_cutout_reference import (uv_quad,matrix,BOUNDS,ZS,AMBIENT,POINT,INTENSITY,AREA_CELLS,AREA_HALF,AREA_RAD,DIRECTION,COLORS,METALS,ROUGHS)
from scene_registered_texture_reference import reviewed_tiff,data

TAU=np.array([[1.21,.43,.18],[.27,.93,.47]])
SLOT=dict(image=0,wrap_s='mirror',wrap_t='repeat',linear=True)
TM=dict(offset=[.13,-.24],scale=[-1.4,1.22],rotation_deg=19)
MASK=np.array([[0,65535,0],[65535,0,65535]],np.uint16)
C= 'render_scene3d_registered_composite_sequence'

def sentinel():
    return dict(mat(),albedo=[0.]*3,metallic=0.,roughness=1.,double_sided=True)

def maps_at(path):
    y,x=np.mgrid[:3,:5]
    tex=np.stack([(x*15173+y*637)%65536,(x*6007+y*14719+13000)%65536,(x*731+y*15739+8000)%65536],-1).astype(np.uint16)
    a=reviewed_tiff(path/'authored-absorbance.tif',tex,dict(kind='data'),TM)
    b=reviewed_tiff(path/'authored-apertures.tif',np.repeat(MASK[...,None],3,-1),dict(kind='data'))
    return [a,b], data(tex)

def authored(source,digest,dest,maps):
    a=request(source,digest,dest);s=a['scene']
    s['sources']=[uv_quad(b) for b in BOUNDS]
    s['materials']=[sentinel(),sentinel(),dict(mat(),albedo=COLORS[2],metallic=METALS[2],roughness=ROUGHS[2],double_sided=True)]
    s['nodes']=[dict(source=i,material=(0,1,2,0)[i],world=matrix(0,0,z)) for i,z in enumerate(ZS)]
    s['lights']=[dict(kind='directional',travel_direction=[.55,-.07,1.],radiance=[1.5,2.,.8]),
                 dict(kind='point',position=POINT.tolist(),intensity=INTENSITY.tolist(),min_distance=.1)]
    times=[100*D/N,104*D/N];a['animation']['nodes']=[
        dict(node=0,translation=dict(times=times,values=[[-.25,.0625,2.],[.5,.0625,2.]])),
        dict(node=1,translation=dict(times=times,values=[[.25,-.125,2.75],[-.25,-.125,2.75]]))]
    a['animation']['lights']=[dict(light=0,radiance=dict(times=times,values=[[1.5,2.,.8],[2.8,1.4,1.7]]))]
    a['options']['ambient_irradiance']=AMBIENT.tolist()
    a['options']['area_lights']=[dict(center=[.625,-.5,.625],normal=[0,0,1],u_axis=[1,0,0],half_size=AREA_HALF.tolist(),
                                   radiance=AREA_RAD.tolist(),samples_per_axis=2)]
    a.update(reviewed_textures=maps,thin_absorbers=[dict(material=0,normal_optical_depth=TAU[0].tolist(),slot=SLOT),
                                                   dict(material=1,normal_optical_depth=TAU[1].tolist())],
             cutout_materials=[dict(material=2,slot=dict(image=1,wrap_s='clamp',wrap_t='clamp',linear=False),cutoff=.5)])
    return a

def unit(a):
    return a/np.linalg.norm(a,axis=-1,keepdims=True)

def sampling(uv,tex):
    th=np.deg2rad(TM['rotation_deg']);p=uv*TM['scale']
    u,v=np.moveaxis(p@np.array([[np.cos(th),np.sin(th)],[-np.sin(th),np.cos(th)]])+TM['offset'],-1,0)
    h,w=tex.shape[:2];x=u*w-.5;y=v*h-.5;i=np.floor(x).astype(int);j=np.floor(y).astype(int)
    fx=(x-i)[...,None];fy=(y-j)[...,None]
    def fetch(i,j):
        k=i%(2*w);return tex[j%h,np.where(k<w,k,2*w-1-k)]
    return (fetch(i,j)*(1-fx)+fetch(i+1,j)*fx)*(1-fy)+(fetch(i,j+1)*(1-fx)+fetch(i+1,j+1)*fx)*fy

def geometry(f):
    return [np.array([a+dx,b+dx,c+dy,d+dy],dtype='f4').astype(float)
            for (a,b,c,d),(dx,dy) in zip(BOUNDS,[(-.25+.75*f,.0625),(.25-.5*f,-.125),(0,0),(0,0)])]

def rect(o,d,z,b):
    t=(z-o[...,2])/d[...,2];p=o+t[...,None]*d
    x0,x1,y0,y1=b;uv=(p[...,:2]-[x0,y0])/[x1-x0,y1-y0]
    return t,np.all((uv>=0)&(uv<=1),axis=-1),uv

def solid(o,d,rects,exclude):
    t,in_bounds,uv=rect(o,d,ZS[2],rects[2]);ij=np.floor(uv*[3,2]).astype(int)
    mask=MASK[np.clip(ij[...,1],0,1),np.clip(ij[...,0],0,2)]!=0
    return np.where(in_bounds&mask&(t>=0)&~exclude,t,np.inf)

def transmission(o,d,end,rects,tex,mode):
    k=np.zeros(d.shape);n=unit(d);off=0
    for i in [0,1,3]:
        t,inside,uv=rect(o,d,ZS[i],rects[i])
        inside&=(t>=0)&(t<=end)
        if i==3:off=int(inside.sum())
        optical=TAU[int(i==1)]*(1. if i==1 else sampling(uv,tex))
        if mode=='no-obliquity':k+=np.where(inside[...,None],optical,0.)
        else:k+=np.where(inside[...,None],optical/abs(n[...,2,None]),0.)
    return np.exp(-k),off

def oracle(frame,plate,tex,mode=''):
    H,W=plate.shape[:2];origin=np.array([-.177+.49*(frame-100)/4,0.,0.])
    y,x,sy,sx=np.indices((H,W,2,2))
    d=np.stack([(x+(sx+.5)/2-W/2)/H,(y+(sy+.5)/2-H/2)/H,np.ones_like(x)],-1)
    o=np.broadcast_to(origin,d.shape);view=unit(-d);nv=-view[...,2,None]
    out=np.zeros((H,W,3));untouched=np.ones((H,W,3),bool)
    counts=dict(offscreen_crossings=0,shaded_cg=0)
    for tap in [-.375,-.125,.125,.375]:
        f=(frame+(0 if mode=='center' else tap)-100)/4;rects=geometry(f)
        rad=np.array([1.5,2.,.8])+f*np.array([1.3,-.6,.9])
        z=solid(o,d,rects,False);fg=z<4.;counts['shaded_cg']+=int(fg.sum())
        z=np.minimum(z,4.);p=o+z[...,None]*d
        ct,_=transmission(o,d,z,rects,tex,mode)
        color=np.array(COLORS[2]);metal=METALS[2];rough=ROUGHS[2]
        rgb=np.broadcast_to(AMBIENT*color*(1-metal)/math.pi,d.shape).copy()
        full=np.broadcast_to(AMBIENT,d.shape).copy();vis=full.copy()
        for index,pos in enumerate([None,POINT,*AREA_CELLS]):
            if pos is None:
                l=np.broadcast_to(DIRECTION,d.shape);e=np.broadcast_to(rad,d.shape);lim=4e9
            else:
                dv=pos-p;lim=np.linalg.norm(dv,axis=-1);l=dv/lim[...,None]
                e=(INTENSITY if index==1 else AREA_RAD*AREA_HALF.prod()*(-l[...,2,None]))/lim[...,None]**2
            distance=solid(p,l,rects,fg);blocked=distance<=lim
            st,off=transmission(p,l,np.minimum(distance,4e9 if mode=='infinite' else lim),rects,tex,mode)
            counts['offscreen_crossings']+=off
            if mode=='no-colored-shadow':st=np.ones_like(st)
            st=np.where(blocked[...,None],0.,st)
            nl=-l[...,2,None];h=unit(l+view);nh=-h[...,2,None];vh=(view*h).sum(-1,keepdims=True)
            a2=rough**4
            fr=.04*(1-metal)+color*metal
            fr=fr+(1-fr)*(1-vh)**5
            nd=a2/(math.pi*(1+nh**2*(a2-1))**2)
            gv=.5/(nl*np.sqrt(nv*nv*(1-a2)+a2)+nv*np.sqrt(nl*nl*(1-a2)+a2))
            br=(1-metal)*(1-fr)*color/math.pi + fr*nd*gv
            rgb+=br*e*st*nl;full+=e*nl;vis+=e*nl*st
        ratio=vis/full
        untouched&=np.all((~fg[...,None])&(ratio==1.)&(ct==1.),axis=(2,3))
        ans=np.where(fg[...,None],rgb,plate[:,:,None,None,:3]*ratio)*ct
        out+=ans.sum(axis=(2,3))
    result=plate.copy();result[...,:3]=np.where(untouched,plate[...,:3],out/16)
    return result,counts

def run(exe,out):
    out.mkdir(exist_ok=False,parents=True);maps,tex=maps_at(out)
    # Move the signed-zero adversary beyond every camera sheet and cast shadow.
    plates=[plate_pixels(f) for f in range(FIRST,FIRST+3)]
    for p in plates:p[0,-1,1]=-0.
    source=out/'reviewed-SDK-plates';m,dg=write_sequence(source,plates)
    a=authored(source,dg,out/'native',maps)
    report=dict(binary_sha256=sha(exe),openexr_sdk=exr.__version__,tiff_sdk=tifffile.__version__,oracle=[],refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pics,replay=verify_package(k,r,out/'native',plates,m)
        assert replay['timeline_exact_bit_words']==3072,replay
        prov=json.loads((out/'native'/'provenance.json').read_text())
        assert prov['thin_absorbers']==a['thin_absorbers'] and prov['thin_absorber_stats']==r['thin_absorber_stats']
        report['timeline']=replay
        for i,p in enumerate(pics):
            f=FIRST+i;want,metrics=oracle(f,plates[i],tex);err=float(np.max(np.abs(p.astype(float)-want)))
            np.testing.assert_allclose(p,want,atol=1.3e-6,rtol=0)
            stat=r['frame_stats'][i]['stats'];ws=stat['thin_absorbers']
            assert ws['validated_sheets']==12 and all(ws[key]>0 for key in ['primary_crossings','receiver_shadow_crossings','foreground_shadow_crossings'])
            assert metrics['offscreen_crossings']>0 and metrics['shaded_cg']==stat['foreground_subsamples']
            wrongs={name:float(np.max(abs(p.astype(float)-oracle(f,plates[i],tex,name)[0]))) for name in ['no-obliquity','no-colored-shadow','infinite','center']}
            report['oracle'].append(dict(frame=f,max_abs=err,exact_words=int((p.view('u4')==want.view('u4')).sum()),wrong_control_max=wrongs,oracle_counts=metrics,stats=ws))
        assert all(max(f['wrong_control_max'][name] for f in report['oracle'])>.005 for name in wrongs)
        report['admission']=r['thin_absorber_stats']
        assert sum(v['stats']['charged_intersections_and_texels'] for v in report['oracle'])==report['admission']['charged_intersection_texel_work']<=report['admission']['planned_intersection_texel_work']
        # Exact zero optical depth must not alter old cutout outputs, including signs.
        z=copy.deepcopy(a);z['output_dir']=str(out/'native-zero')
        for b in z['thin_absorbers']:b['normal_optical_depth']=[0]*3
        k.call(C,**z)
        legacy=copy.deepcopy(a);legacy.pop('thin_absorbers');legacy['output_dir']=str(out/'native-legacy')
        legacy['animation']['nodes']=[];legacy['scene']['nodes']=[legacy['scene']['nodes'][2]]
        legacy['reviewed_textures']=[legacy['reviewed_textures'][1]];legacy['cutout_materials'][0]['slot']['image']=0
        k.call(C,**legacy)
        signwords=0
        for f in range(FIRST,FIRST+3):
            x=read(out/'native-zero'/fname(f));y=read(out/'native-legacy'/fname(f))
            np.testing.assert_array_equal(x.view('u4'),y.view('u4'));signwords+=int((x.view('u4')==0x80000000).sum())
        assert signwords;report['zero_tau_cutout_exact_words']=3072;report['preserved_negative_zeros']=signwords

        # Single exactly centered camera ray hits the shared diagonal of both
        # stacked double-sided quads; background terminal has no direct light.
        src=out/'one';_,hash1=write_sequence(src,[np.ones((1,1,4),np.float32)])
        one=request(src,hash1,out/'native-diagonal');one['animation']={};ss=one['scene']
        ss.update(lights=[],sources=[uv_quad((-1,1,-1,1))],materials=[sentinel(),sentinel()],nodes=[
            dict(source=0,material=i,world=matrix(0,0,1.5+i)) for i in range(2)])
        one.update(thin_absorbers=[dict(material=i,normal_optical_depth=TAU[i].tolist()) for i in range(2)],
            shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1))
        one['options']['pixel_grid']=1;k.call(C,**one)
        diag=read(out/'native-diagonal'/fname(101))[0,0,:3]
        np.testing.assert_array_equal(diag,np.exp(-TAU.sum(0)).astype('f4'));report['shared_diagonal_exact_rgb']=diag.tolist()

        # Nearest CG and receiver are distinct camera terminals. A sheet
        # behind either terminal cannot tint its radiance.
        rear=copy.deepcopy(one);rear['output_dir']=str(out/'rear-solid')
        rear['options']['ambient_irradiance']=[math.pi]*3
        rear['scene']['materials'].append(dict(mat(),albedo=[.25,.5,.75],double_sided=True))
        rear['scene']['nodes'].append(dict(material=2,source=0,world=matrix(0,0,2.)))
        rr=k.call(C,**rear)
        rgb=read(out/'rear-solid'/fname(101))[0,0,:3]
        np.testing.assert_array_equal(rgb,([.25,.5,.75]*np.exp(-TAU[0])).astype('f4'))
        assert rr['frame_stats'][0]['stats']['thin_absorbers']['primary_crossings']==1
        hold=copy.deepcopy(one);hold['options']['receiver']['center'][2]=2.;hold['output_dir']=str(out/'rear-receiver')
        k.call(C,**hold);rgb=read(out/'rear-receiver'/fname(101))[0,0,:3]
        np.testing.assert_array_equal(rgb,np.exp(-TAU[0]).astype('f4'))
        report['behind_terminal_exact_words']=6

        # Same legacy compatibility for ordinary GGX without ANY cutout/TIFF.
        zero=copy.deepcopy(rear);zero['output_dir']=str(out/'ordinary-zero')
        for b in zero['thin_absorbers']:b['normal_optical_depth']=[0]*3
        k.call(C,**zero)
        plain=copy.deepcopy(zero);plain.pop('thin_absorbers');plain['scene']['nodes']=plain['scene']['nodes'][-1:]
        plain['output_dir']=str(out/'ordinary-no-sheet');k.call(C,**plain)
        np.testing.assert_array_equal(read(out/'ordinary-zero'/fname(101)).view('u4'),read(out/'ordinary-no-sheet'/fname(101)).view('u4'))
        report['zero_tau_untextured_exact_words']=4

        def refuse(label,b,needle):
            dest=out/('refused-'+label);b=dict(b,output_dir=str(dest))
            try:k.call(C,**b)
            except KimoError as e:
                assert needle in str(e),(label,str(e));assert not dest.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][label]=str(e)
            else:raise AssertionError('accepted '+label)
        for key,value,needle in [('normal_optical_depth',[-.1,0,0],'depth'),('normal_optical_depth',[0,65,0],'depth'),('material',9,'unknown material')]:
            b=copy.deepcopy(one);b['thin_absorbers'][0][key]=value;refuse(str(value),b,needle)
        b=copy.deepcopy(one);b['scene']['materials'][0]['roughness']=.5;refuse('nonneutral-material',b,'sentinel')
        b=copy.deepcopy(one);b['scene']['materials'][0]['double_sided']=False;refuse('one-sided',b,'sentinel')
        b=copy.deepcopy(one);b['scene']['nodes'][1]['world']=matrix(0,0,1.5);refuse('coincident-sheets',b,'coincident')
        b=copy.deepcopy(one);b['scene']['nodes'][1]['world']=matrix(0,0,4);refuse('receiver-terminal',b,'terminal')
        b=copy.deepcopy(one);b['scene']['sources'][0]['stream']['indices'][1].reverse();refuse('winding',b,'winding')
        b=copy.deepcopy(one);b['scene']['sources'][0]['stream']['vertices'][2]['position'][2]=.3;refuse('warped-sheet',b,'planar')
        b=copy.deepcopy(one);b['scene']['sources'][0]['stream']['vertices'][2]['position']=[-.5,-.5,0];refuse('concave-sheet',b,'convex')
        b=copy.deepcopy(one);b['thin_absorbers'].append(copy.deepcopy(b['thin_absorbers'][0]));refuse('duplicate-role',b,'unique')
        b=copy.deepcopy(a);b['cutout_materials'][0]['material']=0;refuse('same-cutout-role',b,'distinct from cutout')
        b=copy.deepcopy(a);b['thin_absorbers'][0]['slot']['image']=1;refuse('same-cutout-map',b,'dedicated')
        b=copy.deepcopy(a);b['reviewed_textures'][0]['domain']=dict(kind='color',gamut_id=0,transfer='linear');refuse('color-domain',b,'raw data')
        b=copy.deepcopy(a);b['reviewed_textures'][0]['sha256']='0'*64;refuse('stale-review',b,'SHA256')
        b=copy.deepcopy(a);b['scene']['sources'][3]['stream']['vertices'][2]['uv']=[0,0];refuse('offscreen-uv',b,'UV chart')
        b=copy.deepcopy(one);b['scene']['nodes']*=5;refuse('sheet-count',b,'eight sheet instances')
        b=copy.deepcopy(one);b['scene']['nodes'][0]['world']=[[0,0,1,0],[0,1,0,0],[1,0,0,1.5],[0,0,0,1]];refuse('coplanar-ray',b,'ray lies')
        b=copy.deepcopy(one);b['scene']['lights']=[dict(kind='point',position=[0,0,1.5],intensity=[3,4,5],min_distance=.1)];refuse('finite-emitter-contact',b,'terminal')
        b=copy.deepcopy(a);b.pop('cutout_materials');b['reviewed_textures']=b['reviewed_textures'][:1];b['options']['pixel_grid']=4;b['options']['area_lights'][0]['samples_per_axis']=32
        b['reviewed_textures'][0]['sha256']='0'*64;refuse('reject-budget-before-opening-stale-map',b,'absorber intersection/texel budget')
        report['sources_reverified']=all(sha(Path(v['source_path']))==v['sha256'] for v in maps)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    ap=argparse.ArgumentParser();ap.add_argument('--exe',type=Path,required=True);ap.add_argument('--out',type=Path,required=True)
    v=ap.parse_args();run(v.exe.resolve(),v.out.resolve())

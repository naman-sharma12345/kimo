#!/usr/bin/env python3
"""Independent TIFF16 + actual native geometry/shutter/receiver texture oracle.
TIFFs authored/read by tifffile; output EXRs authored/read by official ASWF SDK.
No native texture sampling code participates in the analytical expected values.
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
from scene_registered_sequence_reference import (
    Kimo,KimoError,sha,wordsha,fname,write_sequence,read,request,plate_pixels,
    frame_oracle,verify_package,FIRST,N,D,quad
)


def reviewed_tiff(path,values,domain,transform=None,alpha=False):
    values=np.ascontiguousarray(values,dtype=np.uint16)
    opts=dict(photometric='rgb',compression=None,metadata=None,byteorder='<')
    if alpha:opts['extrasamples']='unassalpha'
    tifffile.imwrite(path,values,**opts)
    assert np.array_equal(tifffile.imread(path), values)
    return dict(source_path=str(path),bytes=path.stat().st_size,sha256=sha(path),
                domain=domain,transform=transform or {})


def make_maps(root):
    root.mkdir(exist_ok=False,parents=True)
    color=np.array([[[32768,16384,49152],[53248,40960,12288]]],np.uint16)
    orm=np.array([[[32768,49152,16384]]],np.uint16)
    normal=np.array([[[43000,24000,60000]]],np.uint16)
    # An odd NPOT image with asymmetrical values; mip mean cannot be
    # produced by silently dropping a trailing row/column.
    yy,xx=np.mgrid[:3,:5]
    odd=np.stack([(xx*13147+yy*6043)%65536,
                  (xx*7403+yy*20813+3000)%65536,
                  (xx*19131+yy*3217+16000)%65536],axis=-1).astype(np.uint16)
    color_domain=dict(kind='color',gamut_id=0,transfer='srgb')
    maps=[reviewed_tiff(root/'color.tiff',color,color_domain,dict(offset=[1,0],scale=[-1,1],rotation_deg=0)),
          reviewed_tiff(root/'orm.tiff',orm,dict(kind='data')),
          reviewed_tiff(root/'normal.tiff',normal,dict(kind='data'),dict(scale=[-1,1],rotation_deg=90))]
    odd_map=reviewed_tiff(root/'odd.tiff',odd,color_domain,dict(offset=[.311,-.271],scale=[-128,128],rotation_deg=30))
    return maps,(color,orm,normal),odd_map,odd


def texture_scene(a,maps):
    a=copy.deepcopy(a)
    for vertex,uv in zip(a['scene']['sources'][0]['stream']['vertices'],[[0,0],[1,0],[1,1],[0,1]]):
        vertex['uv']=uv
        vertex['tangent']=[1,0,0,-1]
    slot=lambda i:dict(image=i,wrap_s='clamp',wrap_t='clamp',linear=True)
    a['scene']['materials'][0].update(albedo=[.75,.55,.35],metallic=.6,roughness=.57,
            ao_strength=.5,normal_scale=.8,base=slot(0),metal_rough=slot(1),occlusion=slot(1),normal=slot(2))
    a['reviewed_textures']=copy.deepcopy(maps)
    a['normal_tangent_contract']='authored_native_uv_tangent_frame'
    return a


def srgb(values):
    c=np.asarray(values,dtype=np.float64)/65535.
    return np.where(c<=.04045,c/12.92,((c+.055)/1.055)**2.4).astype(np.float32).astype(float)


def data(values):
    return (np.asarray(values,dtype=float)/65535.).astype(np.float32).astype(float)


def unit(v):
    return np.asarray(v,dtype=float)/np.linalg.norm(v)


def material_oracle(frame,p,base,orm,normal,mip=False,wrong_gamma=False):
    """Exact authored planar geometry, known UV chart/tangent, directional
    lighting and physical receiver shadows; one final F32 cast."""
    h,w=p.shape[:2];out=np.empty_like(p);wrong=np.empty_like(p)
    hits=blocked=0
    l=unit([-.35,0.,-1.]);nl_receiver=-l[2]
    amb=np.array([1.,2.,.5]);a_factor=np.array([.75,.55,.35])
    orm=data(orm[0,0]);raw_n=data(normal[0,0])
    # 90-degree UV pullback + signed horizontal mirror; actual B=+Y,
    # T=+X,N=-Z. Independent numeric normalized material frame.
    normal_world=unit([-(2*raw_n[1]-1)*.8,-(2*raw_n[0]-1)*.8,-(2*raw_n[2]-1)])
    metal=.6*orm[2];rough=.57*orm[1];ao=1+.5*(orm[0]-1)
    a2=rough**4;nl=max(np.dot(normal_world,l),0.)
    base_linear=srgb(base)
    if mip:
        if wrong_gamma:
            coded=np.asarray(base,dtype=float).mean(axis=(0,1))/65535.
            fixed=np.where(coded<=.04045,coded/12.92,((coded+.055)/1.055)**2.4)
        else:
            fixed=base_linear.mean(axis=(0,1))
    off=[-.375,-.125,.125,.375]
    cx=-.177+.49*(frame-100)/4
    for y in range(h):
        for x in range(w):
            total=np.zeros(3);fg=np.zeros(3);transfer=np.zeros(3);ph=0;unchanged=True
            for tap in off:
                f=(frame+tap-100)/4
                tx=-.2+.8*f
                rad=np.array([2+4*f,4-3*f,1+2*f])
                inside=lambda xx,yy:-1.125+tx<=xx<=.125+tx and abs(yy)<=.75
                for vs in range(2):
                    for us in range(2):
                        dx=(x+(us+.5)/2-w/2)/h;dy=(y+(vs+.5)/2-h/2)/h
                        shadowed=inside(cx+4*dx-.7,4*dy)
                        ratio=amb/(amb+rad*nl_receiver) if shadowed else np.ones(3)
                        transfer+=ratio
                        if inside(cx+2*dx,2*dy):
                            hits+=1;ph+=1;unchanged=False
                            # Reversed U in original linear chart. Base 2x1,
                            # projected footprint <1 texel. NPOT high-rate
                            # variant intentionally reaches global mean.
                            u=1-(cx+2*dx-tx+1.125)/1.25
                            bmix=np.clip(u*2-.5,0,1)
                            c=fixed if mip else base_linear[0,0]*(1-bmix)+base_linear[0,1]*bmix
                            a=a_factor*c
                            view=unit([-dx,-dy,-1.])
                            half=unit(l+view)
                            nv=max(np.dot(normal_world,view),0.)
                            nh=max(np.dot(normal_world,half),0.)
                            vh=np.clip(np.dot(view,half),0,1)
                            f0=.04*(1-metal)+a*metal
                            fr=f0+(1-f0)*(1-vh)**5
                            dist=a2/(math.pi*(1+nh*nh*(a2-1))**2)
                            vis=.5/(nl*math.sqrt(nv*nv*(1-a2)+a2)+nv*math.sqrt(nl*nl*(1-a2)+a2))
                            rgb=amb*a*(1-metal)*ao/math.pi+rad*nl*((1-metal)*(1-fr)*a/math.pi+fr*dist*vis)
                            total+=rgb;fg+=rgb
                        elif shadowed:
                            blocked+=1;unchanged=False
                            total+=p[y,x,:3].astype(float)*ratio
                        else:total+=p[y,x,:3]
            out[y,x,:3]=p[y,x,:3] if unchanged else total/16
            out[y,x,3]=1.
            # Deliberately wrong independent beauty/receiver-transfer
            # resolves do not respect sample-level correlation.
            wrong[y,x,:3]=fg/16+(1-ph/16)*(transfer/16)*p[y,x,:3]
            wrong[y,x,3]=1.
    return out,hits,blocked,wrong


def run(exe,out,allow_preliminary=False):
    out.mkdir(exist_ok=False,parents=True)
    maps,arrays,odd_map,odd=make_maps(out/'reviewed-maps')
    plates=[plate_pixels(f) for f in range(FIRST,FIRST+3)]
    source=out/'reviewed-source'
    manifest,digest=write_sequence(source,plates)
    dest=out/'reviewed-textured-shot'
    a=texture_scene(request(source,digest,dest),maps)
    report=dict(binary_sha256=sha(exe),exr_sdk=exr.__version__,tiff_sdk=tifffile.__version__,
                source_map_sha256=[m['sha256'] for m in maps],frames=[])
    before_hash={m['source_path']:m['sha256'] for m in maps}
    with Kimo(exe=str(exe),timeout=300.) as k:
        result=k.call('render_scene3d_registered_composite_sequence',**a)
        rgb,timeline=verify_package(k,result,dest,plates,manifest)
        stats=result['texture_stats'];assert stats['prepared_once_per_shot']
        assert stats['texture_count']==3 and stats['texture_mip_bytes']==60
        assert stats['planned_texture_fetches']==3*16*16*16*32
        assert stats['charged_texture_fetches']==(1800+1896+1920)*32
        chart_gate='validated_normal_chart_triangles' in result['frame_stats'][0]['stats']
        if not allow_preliminary:assert chart_gate,'final chart gate not in actual native'
        prov=json.loads((dest/'provenance.json').read_text())
        assert prov['reviewed_textures']==[dict(m,transform=dict(offset=m['transform'].get('offset',[0.,0.]),
                    scale=m['transform'].get('scale',[1.,1.]),rotation_deg=m['transform'].get('rotation_deg',0.))) for m in maps]
        assert not any('reviewed-material-textures' in str(v) for v in prov['reviewed_textures'])
        assert set(p.name for p in dest.iterdir())=={'manifest.json','provenance.json',*(fname(i) for i in range(101,104))}
        for i,p in enumerate(rgb):
            want,hits,blocks,wrong=material_oracle(FIRST+i,plates[i],*arrays)
            np.testing.assert_allclose(p,want,atol=4e-7,rtol=0)
            st=result['frame_stats'][i]['stats']
            assert st['textured_subsamples']==hits and st['receiver_blocked_rays']==blocks and st['charged_texture_fetches']==hits*32
            if chart_gate:assert st['validated_normal_chart_triangles']==8
            unchanged=np.all(want.view('u4')==plates[i].view('u4'),axis=-1)
            assert np.array_equal(p[unchanged].view('u4'),plates[i][unchanged].view('u4'))
            report['frames'].append(dict(frame=FIRST+i,max_abs=float(np.max(abs(p.astype(float)-want.astype(float)))),
                exact_words=int((p.view('u4')==want.view('u4')).sum()),total_words=p.size,texture_hits=hits,receiver_blocks=blocks,
                unchanged_words=int(unchanged.sum()*4),wrong_separate_resolve_max=float(np.max(abs(wrong.astype(float)-p.astype(float))))))
        assert max(x['wrong_separate_resolve_max'] for x in report['frames'])>.01
        report['timeline']=timeline;report['texture_stats']=stats;report['actual_normal_chart_guard']=chart_gate

        # Actual high-frequency transformed, odd NPOT TIFF reaches its
        # correct scene-linear area mean, not a gamma-space average or
        # dropped odd row/column.
        mip=copy.deepcopy(a);mip['reviewed_textures'][0]=odd_map
        mip['output_dir']=str(out/'odd-npot-mip')
        mr=k.call('render_scene3d_registered_composite_sequence',**mip)
        mrp,_=verify_package(k,mr,out/'odd-npot-mip',plates,manifest)
        report['odd_npot_mip']=[]
        for i,p in enumerate(mrp):
            want,h,b,_=material_oracle(FIRST+i,plates[i],odd,arrays[1],arrays[2],mip=True)
            wrong,*_=material_oracle(FIRST+i,plates[i],odd,arrays[1],arrays[2],mip=True,wrong_gamma=True)
            np.testing.assert_allclose(p,want,atol=4e-7,rtol=0)
            report['odd_npot_mip'].append(dict(max_abs=float(np.max(abs(p.astype(float)-want.astype(float)))),
                wrong_gamma_max_abs=float(np.max(abs(p.astype(float)-wrong.astype(float))))))
        assert max(x['wrong_gamma_max_abs'] for x in report['odd_npot_mip'])>.01

        # Untextured W25 remains the exact established native RGBA result
        # and exposes no new lookdev header/provenance/stats.
        legacy_dest=out/'untextured-w25'
        legacy=k.call('render_scene3d_registered_composite_sequence',**request(source,digest,legacy_dest))
        assert 'texture_stats' not in legacy
        assert 'reviewed_textures' not in json.loads((legacy_dest/'provenance.json').read_text())
        exact=0
        for i in range(3):
            p=read(legacy_dest/fname(FIRST+i),FIRST+i)
            want,*_=frame_oracle(FIRST+i,plates[i])
            exact+=int((p.view('u4')==want.view('u4')).sum())
            assert np.array_equal(p.view('u4'),want.view('u4'))
            assert 'textured_subsamples' not in legacy['frame_stats'][i]['stats']
        report['untextured_exact_words']=exact

        # Textured raw FLOAT averaging adversary: one lit textured tap and
        # one physical receiver holdout; double-resolved midpoint is 1 ULP wrong.
        white=reviewed_tiff(out/'white.tiff',np.full((1,1,3),65535,np.uint16),
                            dict(kind='color',gamut_id=0,transfer='linear'))
        src=out/'rounding-source';_,dg=write_sequence(src,[np.ones((1,1,4),np.float32)])
        rdest=out/'rounding-output';b=request(src,dg,rdest)
        b['scene']['sources']=[quad((-1.,1.,-1.,1.))]
        b['scene']['materials'][0]['base']=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=True)
        b['reviewed_textures']=[white]
        b['scene']['lights']=[]
        cg=1.+1.25*float(np.finfo(np.float32).eps)
        b['options']['ambient_irradiance']=[cg*2*math.pi]*3;b['options']['pixel_grid']=1
        ts=[(101*4-1)*D/(4*N),(101*4+1)*D/(4*N)]
        b['animation']=dict(nodes=[dict(node=0,translation=dict(times=ts,values=[[0,0,2],[0,0,6]]))])
        b['shutter']['samples']=2
        r=k.call('render_scene3d_registered_composite_sequence',**b)
        px=read(rdest/fname(101),101)[0,0,0]
        assert int(px.view('u4'))==0x3f800001 and r['frame_stats'][0]['stats']['textured_subsamples']==1
        report['textured_raw_rounding']=dict(native_float_word=hex(int(px.view('u4'))),wrong_double_round='0x3f800000')

        refused={}
        def fail(name,req,needle):
            target=out/('refused-'+name);b=dict(req,output_dir=str(target))
            try:k.call('render_scene3d_registered_composite_sequence',**b)
            except KimoError as e:
                assert needle in str(e),(name,str(e))
                assert not target.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                refused[name]=str(e)
            else:raise AssertionError('accepted '+name)
        wrong=copy.deepcopy(a);wrong['reviewed_textures'][0]['sha256']='0'*64;fail('wrong-map-sha',wrong,'SHA256')
        wrong=copy.deepcopy(a);wrong['reviewed_textures'][0]['domain']=dict(kind='data');fail('wrong-map-domain',wrong,'color only for base')
        wrong=copy.deepcopy(a);wrong.pop('normal_tangent_contract');fail('missing-normal-basis',wrong,'authored_native_uv_tangent_frame')
        wrong=copy.deepcopy(a);wrong['scene']['materials'][0]['normal']=None;fail('unused-map',wrong,'all bind')
        wrong=copy.deepcopy(a);wrong['scene']['materials'][0]['base']['image']=9;fail('map-index',wrong,'image index missing')
        wrong=copy.deepcopy(a);wrong['reviewed_textures'][2]['transform']['scale']=[1.,2.];fail('nonuniform-normal-map',wrong,'normal_transform')
        bad_alpha=reviewed_tiff(out/'partial-alpha.tiff',np.array([[[65535,0,0,32768]]],np.uint16),
                                dict(kind='color',gamut_id=0,transfer='linear'),alpha=True)
        wrong=copy.deepcopy(a);wrong['reviewed_textures'][0]=bad_alpha;fail('translucent-map',wrong,'alpha')
        if chart_gate:
            wrong=copy.deepcopy(a);wrong['scene']['sources'][0]['stream']['vertices'][0]['tangent']=[0,1,0,-1]
            fail('wrong-authored-tangent',wrong,'authored tangent disagrees')
            wrong=copy.deepcopy(a)
            for v in wrong['scene']['sources'][0]['stream']['vertices']:v['uv']=[0,0]
            fail('degenerate-normal-chart',wrong,'nondegenerate authored UV')
        # A real second valid TIFF with identical byte count and mtime
        # cannot silently replace the reviewed base. A deliberately re-reviewed
        # new map is accepted, and changes actual physical native radiance.
        path=Path(maps[0]['source_path']);original=path.read_bytes();stamp=path.stat()
        alternate=out/'alternate-color.tiff'
        alt=reviewed_tiff(alternate,np.array([[[65535,0,0],[0,0,65535]]],np.uint16),maps[0]['domain'],maps[0]['transform'])
        alt_bytes=alternate.read_bytes();assert len(alt_bytes)==len(original)
        path.write_bytes(alt_bytes);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        assert path.stat().st_size==stamp.st_size and path.stat().st_mtime_ns==stamp.st_mtime_ns
        try:
            fail('same-stat-valid-tiff-substitution',a,'SHA256')
            new=copy.deepcopy(a);new['reviewed_textures'][0]['sha256']=alt['sha256']
            new['output_dir']=str(out/'re-reviewed-map')
            changed=k.call('render_scene3d_registered_composite_sequence',**new)
            cp=[read(out/'re-reviewed-map'/fname(i),i) for i in range(101,104)]
            changed_px=sum(int(np.any(x.view('u4')!=y.view('u4'),axis=-1).sum()) for x,y in zip(cp,rgb))
            assert changed_px>50
            report['re_reviewed_substitution_changed_pixels']=changed_px
        finally:
            path.write_bytes(original);os.utime(path,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        # Big reviewed raster manifest with real original names/bytes; texture
        # plan must reject work before decoding TIFF or oversized plate geometry.
        big=out/'declared-large-source';big.mkdir()
        for row in manifest['frames']:(big/row['file']).write_bytes((source/row['file']).read_bytes())
        bm=dict(manifest,width=1024,height=1024);(big/'manifest.json').write_text(json.dumps(bm))
        wrong=copy.deepcopy(a);wrong['plate_directory']=str(big);wrong['manifest_sha256']=sha(big/'manifest.json')
        wrong['options']['pixel_grid']=4;fail('texture-fetch-plan',wrong,'texture fetch budget')
        report['refused']=refused
    assert all(sha(Path(p))==digest for p,digest in before_hash.items())
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    p.add_argument('--allow-preliminary',action='store_true',help='Only for a first intermediate binary before the actual UV chart guard is integrated')
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve(),a.allow_preliminary)

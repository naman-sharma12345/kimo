#!/usr/bin/env python3
"""Supplementary artistic native photo shot, not a comparative benchmark.
Three nonintersecting nested metallic sculptures and authored off-camera
luminous softboxes. Actual native glossy BVH render, verified EXR/timeline,
independent geometric preflight and conservatively outside-photo invariance.
No inferred photographed reflections, old lighting, or post-render CGI."""
import argparse,json,math
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import OpenEXR
from scene_registered_sequence_reference import Kimo,write_sequence,sha,verify_package
from scene_registered_sequence_stock import stock_frames
from scene_hdr_studio_study import primitive,world,node
from scene_registered_glossy_reference import reflector,ordinary
from scene_registered_radiosity_reference import rectangle,source_from_faces

C='render_scene3d_registered_glossy_sequence'
RATE=(25,1)
WIDTH,HEIGHT,GRID,SAMPLES=224,126,1,256
CENTER=[.78,.47,3.56]
# Outer ring min radius .685, inner max radius .61; inner min .41,
# central sphere radius .30. Different rotations cannot make them intersect.
OBJECTS=[
    dict(name='titanium outer orbit',kind='torus',major=.83,minor=.145,radial=80,tubular=28,
         rotation=(20.,-27.,-18.),f0=[.83,.89,.94],roughness=.22),
    dict(name='warm champagne inner orbit',kind='torus',major=.51,minor=.10,radial=64,tubular=24,
         rotation=(69.,24.,35.),f0=[.93,.688,.29],roughness=.27),
    dict(name='blue titanium core',kind='sphere',radius=.30,longitude=64,latitude=32,
         rotation=(0.,0.,0.),f0=[.31,.57,.78],roughness=.195),
]
# All source vertices wholly outside the original camera frustum, known
# virtual emission, front +Z faces toward sculpture. Actual softbox geometry,
# not generated stock-derived radiance or screen glows.
SOFTBOXES=[
    dict(name='ivory window key',bounds=(-2.42,-.94,-1.23,.84),z=.90,radiance=[2.30,2.12,1.89]),
    dict(name='blue side rim',bounds=(1.03,2.52,-.76,1.34),z=.96,radiance=[.42,1.08,2.60]),
    dict(name='overhead pearl strip',bounds=(-.92,1.42,-.95,-.54),z=.82,radiance=[1.05,1.15,1.30]),
    dict(name='warm accent strip',bounds=(1.07,1.90,.72,1.35),z=.78,radiance=[2.55,.91,.16]),
    dict(name='lower cool fill',bounds=(-1.35,.85,.64,1.27),z=.82,radiance=[.12,.27,.39]),
]
ESCAPE=[.105,.153,.204]


def scene_args(src,digest,dest,w,h,grid,samples):
    sources=[];nodes=[];materials=[];emissions=[]
    for obj in OBJECTS:
        kind=obj['kind']
        if kind=='torus':
            p=primitive(kind,major_radius=obj['major'],minor_radius=obj['minor'],radial_segments=obj['radial'],tubular_segments=obj['tubular'])
        else:p=primitive(kind,radius=obj['radius'],longitude_slices=obj['longitude'],latitude_slices=obj['latitude'])
        i=len(sources);sources.append(p)
        nodes.append(node(i,i,world(*CENTER,*obj['rotation'],[1.,1.,1.])))
        materials.append(reflector(obj['f0'],obj['roughness']))
    for light in SOFTBOXES:
        i=len(sources);sources.append(source_from_faces(rectangle(*light['bounds'],light['z'],True)))
        nodes.append(node(i,i,np.eye(4).tolist()));materials.append(ordinary([0.,0.,0.],0.,1.))
        emissions.append(dict(material=i,radiance=light['radiance']))
    scene=dict(sources=sources,nodes=nodes,materials=materials,lights=[],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    return dict(scene=scene,animation={},glossy_materials=list(range(len(OBJECTS))),emission_sources=emissions,
        glossy=dict(samples=samples,escape_radiance_rgb=ESCAPE),
        options=dict(receiver=dict(center=[0.,0.,6.5],normal=[0.,0.,-1.],u_axis=[1.,0.,0.],half_size=[6.5,4.]),
            photo_contract='primary_photo_terminal_only_known_virtual_reflection',pixel_grid=grid),
        registration='per_frame_frozen_pinhole',shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(dest))


def mesh(obj):
    """Independent analytic parametric tessellation solely for silhouette
    planning. Actual renderer builds native primitives and traces BVH.
    Closed sphere/ring winding is irrelevant to conservative silhouette."""
    if obj['kind']=='torus':
        nt,np_=obj['radial'],obj['tubular']
        theta=np.arange(nt)*math.tau/nt;phi=np.arange(np_)*math.tau/np_
        r=obj['major']+obj['minor']*np.cos(phi)[None,:]
        pts=np.stack(np.broadcast_arrays(r*np.cos(theta)[:,None],r*np.sin(theta)[:,None],obj['minor']*np.sin(phi)[None,:]),-1)
        ii,jj=np.indices((nt,np_));a=ii*np_+jj;b=((ii+1)%nt)*np_+jj;c=((ii+1)%nt)*np_+(jj+1)%np_;d=ii*np_+(jj+1)%np_
        faces=np.concatenate([np.stack([a,b,c],-1).reshape(-1,3),np.stack([a,c,d],-1).reshape(-1,3)])
        pts=pts.reshape(-1,3)
    else:
        nt,np_=obj['longitude'],obj['latitude'];theta=np.arange(nt)*math.tau/nt;phi=np.arange(1,np_)*math.pi/np_
        r=obj['radius'];rings=np.stack(np.broadcast_arrays(r*np.sin(phi)[:,None]*np.cos(theta),r*np.cos(phi)[:,None],r*np.sin(phi)[:,None]*np.sin(theta)),-1)
        pts=np.concatenate([[[0.,r,0.]],rings.reshape(-1,3),[[0.,-r,0.]]])
        faces=[]
        for i in range(nt):
            faces.extend([[0,1+i,1+(i+1)%nt],[len(pts)-1,1+(np_-2)*nt+i,1+(np_-2)*nt+(i+1)%nt]])
        for j in range(np_-2):
            for i in range(nt):
                a=1+j*nt+i;b=1+j*nt+(i+1)%nt;c=b+nt;d=a+nt
                faces.extend([[a,b,c],[a,c,d]])
        faces=np.asarray(faces)
    # The native vertex stream has F32 positions. Use independently produced
    # same parametric geometry, F32 positions and rigid transform.
    X=np.array(world(*CENTER,*obj['rotation'],[1.,1.,1.]))
    p=(pts.astype('f4').astype(float)@X[:3,:3].T+X[:3,3]).astype('f4').astype(float)
    return p,np.asarray(faces,dtype=int)


def rasterize(projected,faces,w,h,g):
    # Coverage-only preflight, no colors, reflection, lighting or image.
    mask=np.zeros((h*g,w*g),bool);t=projected*g
    for q in t[faces]:
        mn=np.floor(q.min(axis=0)-.5).astype(int);mx=np.ceil(q.max(axis=0)-.5).astype(int)
        x0,y0=np.maximum(mn,[0,0]);x1,y1=np.minimum(mx,[w*g-1,h*g-1])
        if x1<x0 or y1<y0:continue
        y,x=np.mgrid[y0:y1+1,x0:x1+1];x=x+.5;y=y+.5
        es=[]
        for u,v in zip(q,np.roll(q,-1,axis=0)):
            es.append((v[0]-u[0])*(y-u[1])-(v[1]-u[1])*(x-u[0]))
        inside=np.logical_or(np.logical_and.reduce([e>=0 for e in es]),np.logical_and.reduce([e<=0 for e in es]))
        mask[y0:y1+1,x0:x1+1]|=inside
    return mask


def preflight(w,h,g,samples):
    if not (w>0 and h>0 and g in (1,2,4) and samples in (256,1024)):
        raise ValueError('bounded 256/1024 VNDF, 1/2/4 grid, positive canvas required')
    primary=w*h*g*g;planned=primary*samples;ray_budget=primary*(2+samples)
    assert planned<=32_000_000 and ray_budget<=48_000_000
    assert w*9==h*16, "showcase display framing requires exact 16:9"
    # Explicit geometry overlap proof in world space, by radial bounds.
    assert OBJECTS[0]['major']-OBJECTS[0]['minor']>OBJECTS[1]['major']+OBJECTS[1]['minor']
    assert OBJECTS[1]['major']-OBJECTS[1]['minor']>OBJECTS[2]['radius']
    # Finite photo terminal covers all full original raster rays.
    assert 6.5*w/(2*h)<6.5 and 6.5*.5<4
    yy,xx=np.mgrid[:h*g,:w*g]
    d=np.stack([((xx+.5)/g-w/2)/h,((yy+.5)/g-h/2)/h,np.ones_like(xx)],-1)
    mask=np.zeros((h*g,w*g),bool);sphere_bound=np.zeros_like(mask)
    per=[];triangle_count=0
    for obj in OBJECTS:
        pts,faces=mesh(obj);triangle_count+=len(faces)
        assert pts[:,2].min()>.1 and pts[:,2].max()<6.5
        radius=(obj['major']+obj['minor'] if obj['kind']=='torus' else obj['radius'])+1e-5
        assert np.max(np.linalg.norm(pts-np.array(CENTER),axis=1))<=radius
        # Independent enclosing-sphere ray test; outside this larger
        # silhouette, every actual triangle is impossible regardless of
        # subpixel tessellation/roundoff. It is NOT the rendered mask.
        dot=np.sum(d*np.array(CENTER),axis=-1);n2=np.sum(d*d,axis=-1)
        dist2=np.dot(CENTER,CENTER)-dot*dot/n2
        sphere_bound|=(dot>0)&(dist2<=radius*radius)
        proj=pts[:,:2]*(h/pts[:,2,None])+[w/2,h/2]
        mn=proj.min(axis=0);mx=proj.max(axis=0)
        assert np.all(mn>[2.,2.]) and np.all(mx<[w-2,h-2]),(obj['name'],mn,mx)
        m=rasterize(proj,faces,w,h,g);assert m.any()
        mask|=m
        per.append(dict(object=obj['name'],triangles=len(faces),projected_bbox_xy=[*mn.tolist(),*mx.tolist()],
                        independent_projected_subsamples=int(m.sum()),roughness=obj['roughness']))
    assert np.all(~mask|sphere_bound)
    for box in SOFTBOXES:
        x0,x1,y0,y1=box['bounds'];z=box['z'];triangle_count+=2
        # For an entire rectangular emitter, one common separating
        # frustum half-space means no primary ray can possibly hit it.
        assert .1<z<6.5 and (x1/z<-w/(2*h) or x0/z>w/(2*h) or y1/z<-.5 or y0/z>.5)
    upper_samples=int(sphere_bound.sum());approx_samples=int(mask.sum())
    # Capture approximate native workload only, not a promise of BVH traversal.
    # Native tool has hard actual traversal stop at 200M primitive/node visits.
    assert 0<approx_samples<=upper_samples<primary//2
    outside=~sphere_bound.reshape(h,g,w,g).any(axis=(1,3))
    return dict(size=[w,h],pixel_grid=g,vndf_samples=samples,conservative_primary_samples=primary,
        planned_vndf_candidates=planned,planned_native_rays=ray_budget,actual_native_traversal_cap=200_000_000,
        native_geometry_triangles_expected=triangle_count,independent_projected_glossy_subsamples_estimate=approx_samples,
        conservative_glossy_subsamples_upper=upper_samples,conservative_reflection_candidate_upper=upper_samples*samples,
        projected_glossy_candidate_estimate=approx_samples*samples,conservatively_outside_pixels=int(outside.sum()),
        all_emitter_rectangles_wholly_off_camera=True,nested_nonintersecting_sculpture_bounds=True,geometry=per),outside


def display_view(p):
    # Explicit preview-only highlight shoulder, no geometry, light, glow,
    # denoiser or synthetic rendering beyond the native actual FLOAT32 EXR.
    x=np.maximum(0.,p[...,:3].astype(float))
    x=np.where(x<=.75,x,.75+.25*(-np.expm1(-(x-.75)/.25)))
    x=np.where(x<=.0031308,12.92*x,1.055*x**(1./2.4)-.055)
    return Image.fromarray(np.rint(255*np.clip(x,0,1)).astype('uint8'))


def panel(out,picture,photo,stats,pre):
    hero=display_view(picture);hero.save(out/'tidal-native-preview.png')
    hero.resize((1280,720),Image.Resampling.LANCZOS).save(out/'tidal-metallic-showcase.png')
    C=Image.new('RGB',(1440,1070),'#111d29');d=ImageDraw.Draw(C)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=24,c='#f1f6fa'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    t(42,22,'KIMO / NATIVE CGI STUDY',22,'#7fdfcf')
    t(42,55,'T I D A L    •    M E T A L    O R B I T S',42)
    t(42,116,'A sculptural study in silver, champagne gold and blue titanium.',22,'#a9bfcf')
    C.paste(hero.resize((1296,729),Image.Resampling.LANCZOS),(72,157))
    original=display_view(photo).resize((243,137),Image.Resampling.LANCZOS);C.paste(original,(42,903))
    t(303,908,'Original licensed camera plate',19)
    t(303,940,f"{stats['glossy']['reflected_emission_hits']:,} actual off-camera light reflection hits",24,'#7fdfcf')
    t(303,978,f"{pre['conservatively_outside_pixels']:,} conservatively exterior original pixels unchanged bit-for-bit",19)
    t(303,1009,f"Native {pre['size'][0]}x{pre['size'][1]}, {pre['pixel_grid']}x{pre['pixel_grid']} coverage, {pre['vndf_samples']} rough GGX samples.",19)
    t(303,1036,'Display highlight shoulder and enlargement only. Explicit virtual lights, not inferred photo reflections.',16,'#a9bfcf')
    C.save(out/'tidal-native-showcase-panel.png')


def run(exe,stock,out,w,h,g,samples):
    pre,outside=preflight(w,h,g,samples)
    out.mkdir(parents=True,exist_ok=False);stockhash=sha(stock)
    photo=stock_frames(stock,w,h)[1]
    src=out/'reviewed-stock';manifest,digest=write_sequence(src,[photo],first=0,rate=RATE)
    a=scene_args(src,digest,out/'native-tidal',w,h,g,samples)
    (out/'editable-scene.json').write_text(json.dumps(a,indent=2)+'\n')
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a)
        pics,replay=verify_package(k,r,Path(a['output_dir']),[photo],manifest,first=0,rate=RATE)
    picture=pics[0];st=r['frame_stats'][0]['stats'];gg=st['glossy']
    np.testing.assert_array_equal(picture[outside].view('u4'),photo[outside].view('u4'))
    assert st['visible_emission_subsamples']==0 and st['visible_ordinary_subsamples']==0 and st['black_opaque_backface_subsamples']==0
    assert st['primary_subsamples']==pre['conservative_primary_samples']
    assert r['planned_vndf_candidates']==pre['planned_vndf_candidates'] and r['planned_rays']==pre['planned_native_rays']
    assert st['actual_geometry_triangle_tap_sum']==pre['native_geometry_triangles_expected']
    # Exact enclosing world-sphere certificate provides a mathematical
    # upper bound on actual visible primary coverage, not the independently
    # projected triangle union estimate. The latter is preflight planning
    # only, not an actual native nearest-visible geometry oracle. The W42
    # controlled SDK proof separately checks actual exact triangle visibility.
    # This art proof instead asserts every guaranteed exterior original
    # pixel above and native visible counts within that conservative bound.
    actual=st['visible_glossy_subsamples']
    assert 0<actual<=pre['conservative_glossy_subsamples_upper']
    assert gg['vndf_sample_candidates']==actual*samples and gg['reflected_emission_hits']>0 and gg['known_escape_misses']>0
    assert gg['opaque_geometry_hits']>gg['reflected_emission_hits'] and gg['reflected_glossy_terminal_direct_hits']>0
    assert max(gg['maximum_sample_weight_rgb'])<=1. and max(gg['maximum_directional_single_scatter_albedo_rgb'])<=1.
    assert st['actual_native_rays']<=r['planned_rays'] and st['actual_traversal_work']<=pre['actual_native_traversal_cap']
    assert np.all(picture[...,3]==1.)
    changed=int(np.any(picture.view('u4')!=photo.view('u4'),axis=-1).sum())
    assert changed==st['changed_pixels'] and changed>0
    assert sha(stock)==stockhash and sha(src/'manifest.json')==digest and sha(src/manifest['frames'][0]['file'])==manifest['frames'][0]['sha256']
    panel(out,picture,photo,st,pre)
    receipt=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=stockhash,preflight=pre,native=st,timeline=replay,native_peak_rgb=float(picture[...,:3].max()),
        preview_display_transform='per-channel soft exponential shoulder above .75, sRGB encoding, display-only Lanczos enlargement',
        provenance='Actual native rough metallic geometry, deterministic single-bounce VNDF, explicit off-camera finite emittance and constant virtual escape only. Original plate exact outside geometry, no inferred stock reflections, no composited water shadows.')
    (out/'proof.json').write_text(json.dumps(receipt,indent=2)+'\n');print(json.dumps(receipt,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--exe',type=Path);p.add_argument('--stock',type=Path);p.add_argument('--out',type=Path)
    p.add_argument('--width',type=int,default=WIDTH);p.add_argument('--height',type=int,default=HEIGHT)
    p.add_argument('--grid',type=int,default=GRID);p.add_argument('--samples',type=int,default=SAMPLES)
    p.add_argument('--preflight-only',action='store_true')
    a=p.parse_args()
    if a.preflight_only:print(json.dumps(preflight(a.width,a.height,a.grid,a.samples)[0],indent=2))
    else:
        if not a.exe or not a.stock or not a.out:p.error('--exe, --stock and --out are required for actual native render')
        run(a.exe.resolve(),a.stock.resolve(),a.out.resolve(),a.width,a.height,a.grid,a.samples)

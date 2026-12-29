#!/usr/bin/env python3
"""Actual native finite mesh-emitter interactive lighting on real licensed
stock photographs. Controlled independent rectangular witnesses, then a
separate native authored glowing-sculpture study. No inferred real albedo."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_hdr_studio_study import world,primitive
from scene_registered_mesh_light_reference_helpers import C,FIRST,RATE,CONTRACT,authored,verify_frames


def independent_world_primitives(scene):
    """Separate analytic torus and UV-sphere tessellation of the authored
    primitive parameters, then source F32 and actual world F32 transforms.
    Used only for independent sparse 3D radiometry, not to render native art."""
    all_tri=[];materials=[]
    def angle(i,n):return 0. if i==n else 2*math.pi*i/n
    for node in scene['nodes']:
        desc=scene['sources'][node['source']]['primitive'];pos=[];tri=[]
        if desc['kind']=='torus':
            s,r=desc['radial_segments'],desc['tubular_segments'];A,B=desc['major_radius'],desc['minor_radius']
            for i in range(s+1):
                th=angle(i,s)
                for j in range(r+1):
                    ph=angle(j,r);radius=A+B*math.cos(ph)
                    pos.append([radius*math.cos(th),B*math.sin(ph),radius*math.sin(th)])
            for i in range(s):
                for j in range(r):
                    a=i*(r+1)+j;b=a+r+1;c=a+1;d=b+1;tri.extend([[a,c,b],[b,c,d]])
        elif desc['kind']=='sphere':
            s,r=desc['longitude_slices'],desc['latitude_slices'];R=desc['radius']
            pos.extend([[0.,R,0.]]*s)
            for j in range(1,r):
                ph=math.pi*j/r
                for i in range(s+1):
                    th=angle(i,s);pos.append([R*math.sin(ph)*math.cos(th),R*math.cos(ph),R*math.sin(ph)*math.sin(th)])
            south=len(pos);pos.extend([[0.,-R,0.]]*s)
            for i in range(s):tri.append([i,s+i+1,s+i])
            for j in range(r-2):
                for i in range(s):
                    a=s+j*(s+1)+i;b=a+1;c=a+s+1;d=c+1;tri.extend([[a,b,c],[b,d,c]])
            for i in range(s):
                a=s+(r-2)*(s+1)+i;tri.append([a,a+1,south+i])
        else:raise AssertionError(desc['kind'])
        m=np.array(node['world'],float)
        q=(np.asarray(pos,'f4').astype(float)@m[:3,:3].T+m[:3,3]).astype('f4').astype(float)
        all_tri.extend(q[np.asarray(tri)]);materials.extend([node['material']]*len(tri))
    return np.asarray(all_tri),np.asarray(materials)


def independent_sparse_art(a,photo,art,photo_only):
    """Actual nonplanar area/visibility witness at deterministic photo-only
    points in both lights' influence. Moller–Trumbore against the independent
    native primitive triangles; a destination face alone is excluded."""
    tri,m=independent_world_primitives(a['scene']);active=m<2
    indices=np.flatnonzero(active);emitter=tri[active]
    area_vectors=np.cross(emitter[:,1]-emitter[:,0],emitter[:,2]-emitter[:,0])
    areas=.5*np.linalg.norm(area_vectors,axis=-1)
    n=area_vectors/(areas[:,None]*2)
    positions=emitter.mean(axis=1);radiance=np.array([a['mesh_emitters'][j]['radiance'] for j in m[active]])
    h,w=photo.shape[:2];eligible=np.flatnonzero(photo_only)
    chosen=eligible[np.linspace(0,len(eligible)-1,19,dtype=int)]
    expected=[];actual=[];blocked_total=0;rays_total=0
    for i in chosen:
        y,x=divmod(int(i),w)
        point=np.array([(x+.5-w/2)/h,(y+.5-h/2)/h,1.])*6.2
        delta=positions-point;dist=np.linalg.norm(delta,axis=-1);d=delta/dist[:,None]
        emit=np.maximum(0.,-np.sum(n*d,axis=-1));receive=np.maximum(0.,-d[:,2]);valid=(emit>0)&(receive>0)
        block=np.zeros(len(d),bool)
        for j,(v0,v1,v2) in enumerate(tri):
            e1=v1-v0;e2=v2-v0;p=np.cross(d,e2);det=p@e1;q=point-v0;s=np.cross(q,e1)
            with np.errstate(divide='ignore',invalid='ignore'):
                u=(p@q)/det;v=(d@s)/det;t=float(e2@s)/det
            block|=(indices!=j)&(u>=0)&(v>=0)&(u+v<=1)&(t>1e-9)&(t<=dist)
        rays_total+=int(valid.sum());blocked_total+=int((valid&block).sum())
        fac=np.where(valid&~block,areas*emit*receive/dist**2,0.)
        ir=fac@radiance
        expected.append((photo[y,x,:3].astype(float)+np.array(a['options']['reflectance_rgb'])*ir/math.pi).astype('f4'))
        actual.append(art[y,x,:3])
    expected=np.array(expected);actual=np.array(actual)
    np.testing.assert_allclose(actual,expected,rtol=0.,atol=3e-5)
    assert blocked_total>0 and rays_total>blocked_total
    return dict(sample_count=len(chosen),independent_actual_world_emitter_triangles=len(indices),independent_actual_emitter_area=float(areas.sum()),
        independent_positive_finite_rays=rays_total,independent_blocked_finite_rays=blocked_total,
        independent_max_abs_rgb_error=float(np.max(abs(expected.astype(float)-actual))),sample_pixel_xy=[[int(i%w),int(i//w)] for i in chosen])


def artwork(exe,stock,out):
    w,h=240,136;plates=stock_frames(stock,w,h)[1:2];src=out/'art-photo'
    manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    scene=dict(sources=[primitive('torus',major_radius=.56,minor_radius=.105,radial_segments=14,tubular_segments=6),
                        primitive('torus',major_radius=.43,minor_radius=.10,radial_segments=14,tubular_segments=6),
                        primitive('sphere',radius=.24,longitude_slices=18,latitude_slices=10)],
        materials=[dict(mat(),albedo=[0]*3,double_sided=False),dict(mat(),albedo=[0]*3,double_sided=False),
                   dict(mat(),albedo=[.48,.35,.16],metallic=.61,roughness=.32,double_sided=True)],
        nodes=[dict(source=0,material=0,world=world(-.76,-.27,4.0,73.,19.,-13.,[1.]*3)),
               dict(source=1,material=1,world=world(.72,.04,4.22,67.,-29.,9.,[1.]*3)),
               dict(source=2,material=2,world=world(.03,.78,4.61,0.,0.,0.,[1.]*3))],
        lights=[dict(kind='directional',travel_direction=[-.43,-.36,1.],radiance=[1.5,1.4,1.2])],
        camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=1.,focal_length=1.,near=.1))
    a=dict(scene=scene,animation={},options=dict(receiver=dict(center=[0.,2.,6.2],normal=[0,0,-1],u_axis=[1,0,0],half_size=[6.,3.]),
        reflectance_rgb=[.53,.62,.54],photo_light_contract=CONTRACT,pixel_grid=1),
        mesh_emitters=[dict(material=0,radiance=[.065,2.4,7.],subdivisions=1),dict(material=1,radiance=[8.2,1.25,.047],subdivisions=1)],
        registration='per_frame_frozen_pinhole',shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),
        plate_directory=str(src),manifest_sha256=digest,output_dir=str(out/'native-interactive-light-art'))
    control=copy.deepcopy(a);control['output_dir']=str(out/'native-unlit-mesh-control')
    for e in control['mesh_emitters']:e['radiance']=[0.,0.,0.]
    with Kimo(exe=str(exe),timeout=300.) as k:
        cr=k.call(C,**control);r=k.call(C,**a)
        pics,replay=verify_package(k,r,out/'native-interactive-light-art',plates,manifest,first=0,rate=RATE)
    art=pics[0];flat=read(out/'native-unlit-mesh-control'/fname(0),0,RATE);photo=plates[0]
    # Conservative independent projected bounding spheres include every
    # actual transformed procedural mesh point; do not infer matte from the
    # output image or pretend the native primitive has rectangular coverage.
    y,x=np.mgrid[:h,:w];d=np.stack([(x+.5-w/2)/h,(y+.5-h/2)/h,np.ones((h,w))],-1)
    d/=np.linalg.norm(d,axis=-1,keepdims=True);possible=np.zeros((h,w),bool)
    for center,radius in [(np.array([-.76,-.27,4.]),.665),(np.array([.72,.04,4.22]),.53),(np.array([.03,.78,4.61]),.24)]:
        radius+=1e-4 # conservative native F32 world rounding envelope
        proj=d@center;disc=proj*proj-(center@center-radius*radius)
        possible|=(disc>=-1e-8)&(proj>0.)
    # Explicit authored wider receiver covers lower frame with the single
    # edge near the horizon; its other three finite boundaries lie outside
    # the raster. This is a creative surrogate, not measured ocean shape.
    rec=a['options']['receiver'];center=np.asarray(rec['center']);half=np.asarray(rec['half_size'])
    p=d*(center[2]/d[...,2:])
    receiver=(abs(p[...,0]-center[0])<=half[0])&(abs(p[...,1]-center[1])<=half[1])
    exterior=~receiver&~possible;photo_only=receiver&~possible
    np.testing.assert_array_equal(art[exterior].view('u4'),photo[exterior].view('u4'))
    np.testing.assert_array_equal(flat[~possible].view('u4'),photo[~possible].view('u4'))
    extra=np.max(art[...,:3].astype(float)-photo[...,:3],axis=-1)
    assert np.all(art[photo_only,:3]>=photo[photo_only,:3])
    added=int((photo_only&(extra>.004)).sum());assert added>100
    st=r['frame_stats'][0]['stats'];assert st['visible_mesh_emitter_subsamples']>0 and st['photo_lit_subsamples']>0 and st['photo_mesh']['blocked_rays']>0 and st['cg_mesh_shadow_rays']>0
    assert st['unchanged_original_pixels']==int(np.all(art.view('u4')==photo.view('u4'),axis=-1).sum())
    assert st['changed_pixels']+st['unchanged_original_pixels']==w*h
    sparse=independent_sparse_art(a,photo,art,photo_only)
    assert sparse['independent_actual_world_emitter_triangles']==st['active_emitter_triangle_tap_sum']
    assert abs(sparse['independent_actual_emitter_area']-st['active_emitter_area_max'])<1e-6
    return photo,flat,art,dict(native=st,exact_exterior_original_pixels=int(exterior.sum()),independent_photo_only_added_pixels=added,
         maximum_photo_only_extra_linear_rgb=float(extra[photo_only].max()),independent_nonplanar_sparse=sparse,
         authored_finite_receiver=rec,independent_receiver_raster_pixels=int(receiver.sum()),timeline=replay)


def panel(out,plate,control,art,metrics,witness):
    canvas=Image.new('RGB',(1420,1045),'#13232e');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#f0f4f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,22,'KIMO   /   INTERACTIVE GEOMETRIC MESH LIGHT',24,'#78dfcc')
    text(42,66,'CG geometry that actually lights the photograph',39)
    text(42,124,'Emitting triangles, actual projected area, finite real geometry shadows and known diffuse response.',22,'#aec6d2')
    pic(control,42,168,650,368);pic(art,728,168,650,368)
    text(42,549,'Actual native geometry, mesh emission disabled',21)
    text(728,549,'Actual emissive meshes + geometric light spill',21)
    pic(plate,42,607,408,231);pic(witness,476,607,408,231)
    text(42,853,'Reviewed original aerial stock',21)
    text(476,853,'Independent physical photo/GGX witness',20)
    text(925,610,f"{metrics['native']['photo_mesh']['blocked_rays']:,}",42,'#78dfcc');text(925,667,'Actual blocked photo light rays',20)
    text(925,710,f"{metrics['independent_photo_only_added_pixels']:,}",39,'#78dfcc')
    text(925,761,'Independent photo-only added pixels',20)
    text(925,805,f"{metrics['exact_exterior_original_pixels']:,}",34,'#78dfcc')
    text(925,849,'Exterior photo pixels exactly original',19)
    text(42,944,'bellergy / CC0. Emitter geometry, light radiance, proxy plane and diffuse reflectance are artist authored.',20,'#aec6d2')
    text(42,985,'Native FLOAT32 EXRs; display conversion/enlargement only. No screen-space glow or inferred captured lighting.',19)
    canvas.save(out/'native-interactive-mesh-light-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);source_sha=sha(stock)
    w,h=72,42;plates=stock_frames(stock,w,h)
    src=out/'reviewed-original';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
    a=authored(src,digest,out/'native-stock-light',w,h,n=8,grid=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pics,replay=verify_package(k,r,out/'native-stock-light',plates,manifest,first=FIRST,rate=RATE)
    records=verify_frames(a,pics,plates,r)
    plate,control,art,metrics=artwork(exe,stock,out)
    assert sha(stock)==source_sha and all(sha(src/q['file'])==q['sha256'] for q in manifest['frames'])
    panel(out,plate,control,art,metrics,pics[1])
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,stock_oracle=records,timeline=replay,artwork=metrics,
        authored='explicit mesh radiance, calibrated reflectance units and finite proxy plane; immutable captured baseline, no inferred scene lighting or ocean reflectance')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for n in ('exe','stock','out'):p.add_argument('--'+n,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

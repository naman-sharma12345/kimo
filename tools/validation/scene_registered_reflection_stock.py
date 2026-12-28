#!/usr/bin/env python3
"""True native reflection replacement on controlled real-stock reference,
plus actual original stock with an explicitly black-reference authored
flat mirror surrogate. No measured ocean BRDF/depth is asserted."""
import argparse
import copy
import json
import math
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont

from scene_registered_composite_stock import display
from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import calibration,apply
from scene_registered_probe_reference import directions,probe_file
from scene_registered_reflection_reference import authored,verify_oracle,lattice,RHO,C,FIRST
from scene_registered_sequence_reference import Kimo,mat,write_sequence,read,fname,sha,verify_package
from scene_registered_sequence_stock import stock_frames


def torus(center,radius,tube,angles,scale,nu=30,nv=10):
    x,y,z=np.deg2rad(angles)
    rx=np.array([[1,0,0],[0,np.cos(x),-np.sin(x)],[0,np.sin(x),np.cos(x)]])
    ry=np.array([[np.cos(y),0,np.sin(y)],[0,1,0],[-np.sin(y),0,np.cos(y)]])
    rz=np.array([[np.cos(z),-np.sin(z),0],[np.sin(z),np.cos(z),0],[0,0,1]])
    rotation=rz@ry@rx
    verts=[];faces=[]
    for i in range(nu):
        a=2*math.pi*i/nu;u=np.array([math.cos(a),math.sin(a),0.])
        t=np.array([-math.sin(a),math.cos(a),0.])
        for j in range(nv):
            b=2*math.pi*j/nv;n=u*math.cos(b)+[0.,0.,math.sin(b)]
            local=u*radius+n*tube
            p=(np.array(center)+rotation@local*scale).astype('f4')
            verts.append(dict(position=p.tolist(),normal=(rotation@n).tolist(),uv=[i/nu,j/nv],tangent=[*(rotation@t).tolist(),1.]))
    for i in range(nu):
        for j in range(nv):
            a=i*nv+j;b=((i+1)%nu)*nv+j;c=((i+1)%nu)*nv+(j+1)%nv;d=i*nv+(j+1)%nv
            faces.extend([[a,b,c],[a,c,d]])
    points=np.array([v['position'] for v in verts],float)
    return dict(kind='stream',stream=dict(vertices=verts,indices=faces)),points[np.asarray(faces)]


def mirror():
    y=.56;x0,x1,z0,z1=-5.,5.,1.1,16.
    vertices=[dict(position=[x,y,z],normal=[0,-1,0],uv=[u,v],tangent=[1,0,0,1]) for x,z,u,v in
        [(x0,z0,0,0),(x1,z0,1,0),(x1,z1,1,1),(x0,z1,0,1)]]
    return dict(kind='stream',stream=dict(vertices=vertices,indices=[[0,1,2],[0,2,3]]))


def raycast(tris,origin,direction,near):
    """Independent Moller-Trumbore actual explicit triangle geometry.
    This art witness independently addresses every reflected camera ray."""
    best=np.full(direction.shape[:-1],4e9)
    for a,b,c in tris:
        e1=b-a;e2=c-a
        p=np.cross(direction,e2);det=p@e1
        q=origin-a
        with np.errstate(invalid='ignore',divide='ignore'):
            u=np.sum(q*p,axis=-1)/det
            s=np.cross(q,e1)
            v=np.sum(direction*s,axis=-1)/det
            t=np.sum(e2*s,axis=-1)/det
        yes=(u>=0)&(v>=0)&(u+v<=1)&(t>=near)&(t<best)
        best=np.where(yes,t,best)
    return best


def art_geometry(a,tris):
    g=a['options']['pixel_grid'];l=a['calibrated_lens']
    d=lattice(l,g);shape=d.shape[:-1]
    rays=d.reshape(-1,3)
    o=np.zeros_like(rays)
    primary=raycast(tris,o,rays,.1)
    with np.errstate(divide='ignore',invalid='ignore'):
        plane=float(np.float32(.56))/rays[:,1];p=rays*plane[:,None]
    hit=(rays[:,1]>0)&(plane>=.1)&(abs(p[:,0])<=5.)&(p[:,2]>=float(np.float32(1.1)))&(p[:,2]<=16.)
    visible=hit&(plane<=primary)
    fg=(primary<4e9)&(~hit|(primary<plane))
    idx=np.flatnonzero(visible)
    rd=rays[idx]*np.array([1.,-1.,1.]);rd/=np.linalg.norm(rd,axis=-1,keepdims=True)
    reflected=raycast(tris,p[idx],rd,1e-8)<4e9
    mask=np.zeros(len(rays),bool);mask[idx]=reflected
    return np.any(fg.reshape(shape),axis=(2,3)),np.any(mask.reshape(shape),axis=(2,3)),int(mask.sum()),int(visible.sum())


def artwork(exe,stock,out):
    w,h=240,135;plates=stock_frames(stock,w,h)[1:2]
    src=out/'original-art-photo';manifest,digest=write_sequence(src,plates,first=0,rate=(25,1))
    ring1,t1=torus([-.63,-.14,4.05],.69,.125,[21,31,-15],.77)
    ring2,t2=torus([.68,-.12,4.64],.79,.135,[-28,-35,12],.69)
    scene=dict(sources=[ring1,ring2,mirror()],
        nodes=[dict(source=i,material=i,world=matrix(0,0,0)) for i in range(3)],
        materials=[dict(mat(),albedo=[.042,.38,.40],metallic=.56,roughness=.36,double_sided=True),
                   dict(mat(),albedo=[.87,.52,.17],metallic=.64,roughness=.33,double_sided=True),
                   dict(mat(),albedo=[0]*3,double_sided=True)],
        lights=[dict(kind='directional',travel_direction=[.48,.34,1.],radiance=[1.9,1.6,1.3]),
                dict(kind='point',position=[2.8,.42,2.75],intensity=[8.,11.,14.],min_distance=.1),
                dict(kind='point',position=[-2.1,.38,3.25],intensity=[10.,7.,4.5],min_distance=.1)],
        camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=.8,focal_length=1.,near=.1))
    a=dict(scene=scene,animation={},options=dict(ambient_irradiance=[.3,.33,.41],pixel_grid=2),
        photographic_proxies=dict(include_planar_receiver=False,nodes=[dict(node=2,role='reflection_receiver',reflectance_rgb=[.32,.39,.47])],
                                  reflection_reference='explicit_black_escape'),
        shutter=dict(open_offset=0,close_offset=0,denominator=1,samples=1),plate_directory=str(src),manifest_sha256=digest,output_dir=str(out/'actual-reflection'))
    a=apply(a,calibration(w,h,h/.8))
    control=copy.deepcopy(a);control['output_dir']=str(out/'control-no-reflection')
    control['photographic_proxies']=dict(include_planar_receiver=False,nodes=[dict(node=2,role='holdout')])
    with Kimo(exe=str(exe),timeout=300.) as k:
        k.call(C,**control)
        r=k.call(C,**a);pictures,replay=verify_package(k,r,out/'actual-reflection',plates,manifest,first=0,rate=(25,1))
    old=read(out/'control-no-reflection'/fname(0),0,(25,1));final=pictures[0]
    fg,reflection,count,visible=art_geometry(a,np.concatenate([t1,t2],axis=0))
    native=r['frame_stats'][0]['stats']['photographic_proxies']['reflection']
    assert native['replaced_known_reference_subsamples']==count>500
    assert native['receiver_subsamples']==visible
    np.testing.assert_array_equal(final[~reflection].view('u4'),old[~reflection].view('u4'))
    outside=~(fg|reflection)
    np.testing.assert_array_equal(final[outside].view('u4'),plates[0][outside].view('u4'))
    delta=final.astype(float)-old
    assert np.min(delta)>=-1e-7 and int((np.max(delta,axis=-1)>.005).sum())>200
    return plates[0],old,final,dict(independent_reflected_samples=count,independent_visible_mirror_samples=visible,
        exact_original_pixels=int(outside.sum()),actual_differential_pixels=int((np.max(delta,axis=-1)>.005).sum()),
        native_stats=native,timeline=replay)


def panel(out,plate,control,final,witness,metrics):
    canvas=Image.new('RGB',(1420,1020),'#12232d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#edf4f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,22,'KIMO   /   PHOTOGRAPHIC REFLECTION TRANSPORT',24,'#77e0ca')
    text(42,67,'A CGI object reflected in real footage',42)
    text(42,124,'Native secondary geometric rays, reflected-view shading and one differential reference replacement.',22,'#aec5d1')
    pic(control,42,170,650,365);pic(final,728,170,650,365)
    text(42,548,'Same native CGI without reflected insertion',23)
    text(728,548,'Actual reflected CGI on the authored real mirror plane',22)
    pic(plate,42,607,408,230);pic(witness,476,607,408,230)
    text(42,851,'Original reviewed photograph',21)
    text(476,851,'Controlled known-HDR reflection witness',21)
    text(925,610,f"{metrics['independent_reflected_samples']:,}",42,'#77e0ca')
    text(925,671,'Actual geometric reflected camera samples',20)
    text(925,720,f"{metrics['exact_original_pixels']:,}",39,'#77e0ca')
    text(925,772,'Exterior pixels original bit-for-bit',20)
    text(42,927,'bellergy / CC0. Flat mirror and black optical reference are artist authored, not measured ocean reflection or depth.',20,'#aec5d1')
    text(42,971,'Native FLOAT32 EXRs; display conversion/enlargement only.',19)
    canvas.save(out/'native-photographic-reflection-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);source_sha=sha(stock)
    w,h=120,68;original=stock_frames(stock,w,h)
    values=np.broadcast_to(np.array([.055,.075,.095],'f4'),(4,8,3)).copy()
    probe=probe_file(out/'known-uniform-reference.exr',values,4,22.)
    # Explicitly author the known reference component in real stock pixels,
    # rather than claiming we measured the original ocean's reflected sky.
    plates=[p.copy() for p in original]
    for p in plates:p[...,:3]=(p[...,:3].astype(float)+RHO*values[0,0]).astype('f4')
    src=out/'controlled-real-stock-reference';manifest,digest=write_sequence(src,plates,first=FIRST,rate=(25,1))
    a=authored(src,digest,out/'stock-reference-replacement',w,h,probe,grid=2,samples=1,rate=(25,1))
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pics,replay=verify_package(k,r,out/'stock-reference-replacement',plates,manifest,first=FIRST,rate=(25,1))
    records=verify_oracle(a,pics,plates,r,values,22.,directions(values,4,22.))
    original_art,control,art,metrics=artwork(exe,stock,out)
    assert sha(stock)==source_sha
    assert all(sha(src/row['file'])==row['sha256'] for row in manifest['frames'])
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,controlled_reference_component_rgb=(RHO*values[0,0]).tolist(),
        stock_oracle=records,timeline=replay,artwork=metrics,
        reference_provenance='known component explicitly authored into real-stock witness; art uses real unmodified stock and explicitly black-reference flat ideal mirror surrogate, not captured ocean BRDF')
    panel(out,original_art,control,art,pics[1],metrics)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for k in ('exe','stock','out'):p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

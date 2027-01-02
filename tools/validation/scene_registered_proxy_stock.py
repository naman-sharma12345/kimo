#!/usr/bin/env python3
"""Real licensed footage with analytically measured nonplanar CGI witnesses
and a separate artistic holdout shot. Proxy island depth and contour are
author-chosen modeling guides, not measured or recovered photographic data."""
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
from scene_registered_lens_reference import calibration,apply,inverse,lattice
from scene_registered_probe_reference import probe_file
from scene_registered_proxy_reference import authored,oracle,C,FIRST,TIMES
from scene_registered_rig_stock import authored as manta,paint
from scene_registered_sequence_reference import Kimo,sha,read,fname,mat,verify_package,write_sequence
from scene_registered_sequence_stock import stock_frames


def authored_island(lens):
    # Original 320x180 source silhouette guide, manually authored from
    # the visible landscape; choose arbitrary depths in native scene units.
    outline=np.array([[95,59],[104,52],[118,49],[130,43],[150,43],[167,37],
        [187,34],[203,38],[220,42],[232,51],[249,56],[266,59],[230,61],
        [167,61],[130,61],[106,60]],float)
    outline*=np.array([lens['width']/320.,lens['height']/180.])
    center=outline.mean(0)
    q=inverse(lens,np.vstack([center,outline]))
    xy=(q-[lens['cx_px'],lens['cy_px']])/lens['focal_px']
    depths=np.array([3.125]+[3.0+.0625*((i%5)-2) for i in range(len(outline))])
    points=(np.concatenate([xy,np.ones((len(xy),1))],-1)*depths[:,None]).astype('f4')
    faces=[]
    for i in range(1,len(points)):
        j=1+i%(len(points)-1)
        ids=[0,i,j];v=points[ids].astype(float)
        if np.cross(v[1]-v[0],v[2]-v[0])[2]>0:ids=[0,j,i]
        faces.append(ids)
    stream=dict(vertices=[dict(position=p.tolist(),normal=[0,0,-1],uv=[0,0],tangent=[1,0,0,-1]) for p in points],indices=faces)
    return dict(kind='stream',stream=stream),points.astype(float),faces


def island_coverage(lens,points,faces,grid):
    # Independent Moller-Trumbore camera-ray/triangle test. This fixture
    # does not use native sheared-edge intersection or the renderer BVH.
    d,_,_,_=lattice(lens,grid)
    hit=np.zeros(d.shape[:-1],bool)
    for face in faces:
        a,b,c=points[face]
        e=b-a;f=c-a
        v=np.cross(d,f);det=v@e
        u=np.divide(v@(-a),det,out=np.full_like(det,np.inf),where=det!=0)
        q=np.cross(-a,e)
        z=np.divide(d@q,det,out=np.full_like(det,np.inf),where=det!=0)
        t=np.divide(f@q,det,out=np.full_like(det,np.inf),where=det!=0)
        hit|=(u>=0)&(z>=0)&(u+z<=1)&(t>=.1)
    return hit.sum((2,3))


def artwork(exe,stock,out):
    w,h=240,135;plates=stock_frames(stock,w,h)[:1]
    src=out/'art-plate';manifest,digest=write_sequence(src,plates,first=0,rate=(25,1))
    tex=paint(out);dome=np.zeros((8,16,3),'f4')
    dome[4:6,8:10]=[9.,5.5,3.5];dome[4:6,4:6]=[2.7,6.,13.]
    probe=probe_file(out/'art-dome.exr',dome,4,8.5)
    a=manta(src,digest,out/'art-without-proxy',tex,probe)
    # Make the two CG sculptures cross behind the photographic island.
    for n in a['scene']['nodes']:
        n['world'][1][3]-=.86
    l=calibration(w,h,h/a['scene']['camera']['sensor_height'])
    a=apply(a,l)
    b=copy.deepcopy(a);b['output_dir']=str(out/'art-with-proxy')
    mesh,points,faces=authored_island(l)
    j=len(b['scene']['sources']);m=len(b['scene']['materials']);i=len(b['scene']['nodes'])
    b['scene']['sources'].append(mesh)
    b['scene']['materials'].append(dict(mat(),albedo=[0,0,0],double_sided=True))
    b['scene']['nodes'].append(dict(source=j,material=m,world=matrix(0,0,0)))
    b['photographic_proxies']=dict(include_planar_receiver=True,nodes=[dict(node=i,role='holdout')])
    with Kimo(exe=str(exe),timeout=300.) as k:
        k.call(C,**a);r=k.call(C,**b)
        pics,replay=verify_package(k,r,out/'art-with-proxy',plates,manifest,first=0,rate=(25,1))
    control=read(out/'art-without-proxy'/fname(0),0,(25,1));picture=pics[0];plate=plates[0]
    grid=b['options']['pixel_grid'];count=island_coverage(l,points,faces,grid)
    full=count==grid*grid;stats=r['frame_stats'][0]['stats']['photographic_proxies']
    assert int(full.sum())>500 and stats['mesh_holdout_subsamples']==int(count.sum())*b['shutter']['samples']
    np.testing.assert_array_equal(picture[full].view('u4'),plate[full].view('u4'))
    changed=np.max(abs(control.astype(float)-plate),axis=-1)>.005
    assert int((changed&full).sum())>100, 'actual CGI must intersect the real foreground holdout'
    assert sha(src/fname(0))==manifest['frames'][0]['sha256']
    return plate,control,picture,dict(fully_held_out_original_pixels=int(full.sum()),
        pixels_restored_vs_no_proxy=int((changed&full).sum()),exact_native_timeline_words=replay['timeline_exact_bit_words'],
        proxy_stats=stats,independent_inside_subsamples=int(count.sum()),authored_faces=faces,authored_world_vertices=points.tolist())


def panel(out,original,control,composite,witness,metrics):
    canvas=Image.new('RGB',(1420,1030),'#14232d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#e9f1f4'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,23,'KIMO   /   SURVEYED PROXY COMPOSITING',24,'#7ce1ce')
    text(42,68,'Photographic depth, without repainting the subject',40)
    text(42,119,'Actual native rays, original CC0 aerial footage and an explicitly authored 3D island holdout.',22,'#acc3cf')
    pic(control,42,170,650,365);pic(composite,728,170,650,365)
    text(42,549,'Control: CGI crosses the photographed silhouette',23)
    text(728,549,'Real mesh occlusion: island stays photographic',23)
    pic(original,42,610,408,230);pic(witness,476,610,408,230)
    text(42,855,'Original photo',22);text(476,855,'Independent uneven receiver test',22)
    text(928,610,f"{metrics['pixels_restored_vs_no_proxy']:,}",43,'#7ce1ce')
    text(928,668,'Real island pixels restored',22)
    text(928,709,f"{metrics['fully_held_out_original_pixels']:,}",38,'#7ce1ce')
    text(928,754,'Fully held-out pixels bit-exact',21)
    text(42,933,'bellergy / CC0 1.0. Proxy contour, depths and receiver model are deliberately authored, not reconstructed.',21,'#acc3cf')
    text(42,975,'Native FLOAT32 EXR renders; display conversion and enlargement only.',19)
    canvas.save(out/'native-photographic-proxy-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);original_sha=sha(stock)
    w,h=160,90;plates=stock_frames(stock,w,h)
    src=out/'witness-plate';manifest,digest=write_sequence(src,plates,first=FIRST,rate=(25,1))
    l=calibration(w,h)
    a=apply(authored(src,digest,out/'witness-render',None),l)
    # Preserve actual reviewed 25fps for the three stock frames.
    times=[100/25.,104/25.]
    a['animation']['camera']['eye']['times']=times
    a['animation']['nodes'][0]['translation']['times']=times
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a)
        pics,replay=verify_package(k,r,out/'witness-render',plates,manifest,first=FIRST,rate=(25,1))
    records=[]
    for i,(q,p) in enumerate(zip(pics,plates)):
        want,counts=oracle(FIRST+i,p,l,[])
        wrong,_=oracle(FIRST+i,p,l,[],wrong_baseline=True)
        np.testing.assert_allclose(q,want,rtol=0,atol=2e-6)
        actual=r['frame_stats'][i]['stats']['photographic_proxies']
        for key,count in counts.items():assert actual[key]==count,(i,key,actual[key],count)
        same=np.all(want.view('u4')==p.view('u4'),-1)
        np.testing.assert_array_equal(q[same].view('u4'),p[same].view('u4'))
        assert sha(src/fname(FIRST+i))==manifest['frames'][i]['sha256']
        records.append(dict(frame=FIRST+i,max_abs=float(np.max(abs(q.astype(float)-want))),
            wrong_baseline_error=float(np.max(abs(q.astype(float)-wrong))),unchanged_original_pixels=int(same.sum()),stats=actual))
    art_plate,control,final,art=artwork(exe,stock,out)
    assert sha(stock)==original_sha
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=original_sha,timeline=replay,independent_witness=records,artwork=art)
    panel(out,art_plate,control,final,pics[1],art)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

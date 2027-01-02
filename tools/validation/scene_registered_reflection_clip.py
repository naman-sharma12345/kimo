#!/usr/bin/env python3
"""Optional actual moving native reflection study on original CC0 stock.
Two rigid torus meshes, explicit black-reference ideal real mirror, exact
source timestamps and independent analytic/AABB + triangle coverage for
every actual shutter sample. Silent display preview after native verification."""
import argparse
import bisect
import copy
import hashlib
import json
import math
from fractions import Fraction
from pathlib import Path

import numpy as np
from scene_registered_composite_stock import display
from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import apply,calibration
from scene_registered_reflection_reference import lattice,C
from scene_registered_reflection_stock import torus,mirror,raycast
from scene_registered_rig_clip import cmd,ORIGINAL
from scene_registered_sequence_reference import Kimo,fname,mat,read,sha,wordsha,write_sequence
from scene_registered_sequence_stock import quat_euler

W,H,N,BATCH=320,180,16,4


def pose(frame,tap,node):
    f=(frame+tap)/(N-1)
    if node==0:
        t=np.array([-.78+.53*f,-.19+.08*math.sin(2*math.pi*f),4.2])
        angle=-18+38*f
    else:
        t=np.array([.77-.28*f,-.15+.06*math.cos(2*math.pi*f),4.75])
        angle=25-48*f
    r=math.radians(angle)
    m=np.array([[math.cos(r),0,math.sin(r)],[0,1,0],[-math.sin(r),0,math.cos(r)]])
    return t,quat_euler(0,angle,0),m


def bounded_raycast(tris,origins,directions,near):
    # Conservative independent broad phase reduces only disjoint work,
    # never guesses actual geometry coverage. Exact triangle ray queries
    # retain the original analytic oracle.
    lo=tris.min(axis=(0,1))-1e-5;hi=tris.max(axis=(0,1))+1e-5
    parallel=directions==0.
    valid=np.all(~parallel|((origins>=lo)&(origins<=hi)),axis=-1)
    with np.errstate(divide='ignore',invalid='ignore'):
        a=(lo-origins)/directions;b=(hi-origins)/directions
    entry=np.where(parallel,-np.inf,np.minimum(a,b)).max(axis=-1)
    exit=np.where(parallel,np.inf,np.maximum(a,b)).min(axis=-1)
    ids=np.flatnonzero(valid&(exit>=np.maximum(near,entry)))
    best=np.full(len(directions),4e9)
    if len(ids):best[ids]=raycast(tris,origins[ids],directions[ids],near)
    return best


def independent_cover(frame,tap,lens,meshes):
    d=lattice(lens,1).reshape(-1,3)
    o=np.zeros_like(d)
    tris=[]
    for i,mesh in enumerate(meshes):
        p,_,r=pose(frame,tap,i)
        world=(mesh.astype('f4')@r.astype('f4').T+p.astype('f4')).astype(float)
        tris.append(world)
    primary=np.minimum(bounded_raycast(tris[0],o,d,.1),bounded_raycast(tris[1],o,d,.1))
    with np.errstate(divide='ignore',invalid='ignore'):
        z=float(np.float32(.56))/d[:,1];p=z[:,None]*d
    plane=(d[:,1]>0)&(z>=.1)&(abs(p[:,0])<=5.)&(p[:,2]>=float(np.float32(1.1)))&(p[:,2]<=16.)
    fg=(primary<4e9)&(~plane|(primary<z))
    visible=plane&(z<=primary)
    ids=np.flatnonzero(visible)
    rd=d[ids]*[1.,-1.,1.];rd/=np.linalg.norm(rd,axis=-1,keepdims=True)
    found=np.minimum(bounded_raycast(tris[0],p[ids],rd,1e-8),bounded_raycast(tris[1],p[ids],rd,1e-8))<4e9
    reflection=np.zeros(len(d),bool);reflection[ids]=found
    return (fg|reflection).reshape(H,W),int(reflection.sum()),int(visible.sum())


def run(exe,stock,out):
    assert sha(stock)==ORIGINAL
    out.mkdir(exist_ok=False,parents=True)
    r0,m0=torus([0,0,0],.69,.125,[21,31,-15],.77,nu=28,nv=10)
    r1,m1=torus([0,0,0],.79,.135,[-28,-35,12],.69,nu=28,nv=10)
    lens=calibration(W,H,H/.92)
    scene=dict(sources=[r0,r1,mirror()],nodes=[dict(source=i,material=i,world=matrix(0,0,0)) for i in range(3)],
        materials=[dict(mat(),albedo=[.042,.38,.40],metallic=.56,roughness=.36,double_sided=True),
                   dict(mat(),albedo=[.87,.52,.17],metallic=.64,roughness=.33,double_sided=True),
                   dict(mat(),albedo=[0]*3,double_sided=True)],
        lights=[dict(kind='directional',travel_direction=[.48,.34,1.],radiance=[1.9,1.6,1.3]),
                dict(kind='point',position=[2.8,.42,2.75],intensity=[8.,11.,14.],min_distance=.1),
                dict(kind='point',position=[-2.1,.38,3.25],intensity=[10.,7.,4.5],min_distance=.1)],
        camera=dict(eye=[0,0,0],pan=0,tilt=0,roll=0,sensor_height=.92,focal_length=1.,near=.1))
    times=[];positions=[[],[]];rotations=[[],[]]
    # Explicit keys at each actual rational shutter midpoint.
    for i in range(N):
        for tap in [-.25,.25]:
            times.append((4*i+int(4*tap))/100.)
            for j in range(2):
                t,q,_=pose(i,tap,j);positions[j].append(t.tolist());rotations[j].append(q)
    animation=dict(nodes=[dict(node=j,translation=dict(times=times,values=positions[j]),rotation=dict(times=times,values=rotations[j])) for j in range(2)])
    info=json.loads(cmd(['ffprobe','-v','error','-select_streams','v:0','-read_intervals','%+1.0','-show_entries',
        'stream=time_base:frame=best_effort_timestamp','-of','json',str(stock)],capture_output=True,text=True).stdout)
    tb=Fraction(info['streams'][0]['time_base']);pts=[int(q['best_effort_timestamp'])*tb for q in info['frames']]
    assert pts[0]==0 and all(a<b for a,b in zip(pts,pts[1:])) and pts[-1]>=Fraction(N-1,25)
    ix=[bisect.bisect_right(pts,Fraction(i,25))-1 for i in range(N)]
    raw=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an','-vf',f'scale={W}:{H}:flags=lanczos',
        '-fps_mode','passthrough','-frames:v',str(ix[-1]+1),'-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],capture_output=True).stdout
    source=np.frombuffer(raw,'<u2').reshape(ix[-1]+1,H,W,3)
    frames=[];receipts=[]
    with Kimo(exe=str(exe),timeout=300.) as k:
        for first in range(0,N,BATCH):
            plates=[]
            for i in range(first,first+BATCH):
                q=source[ix[i]].astype(float)/65535.
                q=np.where(q<=.04045,q/12.92,((q+.055)/1.055)**2.4).astype('f4')
                plates.append(np.concatenate([q,np.ones((H,W,1),'f4')],-1))
            src=out/f'source-{first:03}';dst=out/f'native-{first:03}'
            m,digest=write_sequence(src,plates,first=first,rate=(25,1))
            a=apply(dict(scene=scene,animation=animation,options=dict(ambient_irradiance=[.3,.33,.41],pixel_grid=1),
                photographic_proxies=dict(include_planar_receiver=False,
                    nodes=[dict(node=2,role='reflection_receiver',reflectance_rgb=[.32,.39,.47])],reflection_reference='explicit_black_escape'),
                shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=2),
                plate_directory=str(src),manifest_sha256=digest,output_dir=str(dst)),lens)
            r=k.call(C,**a)
            assert r['source_snapshot_sha_verified'] and r['output_words_reopened_verified']
            for row in r['package']['frames']:
                i=row['frame'];j=i-first;pic=read(dst/fname(i),i,(25,1));hsh=wordsha(pic)
                assert hsh==row['straight_rgba_f32le_sha256'] and sha(dst/fname(i))==row['sha256']
                assert sha(src/fname(i))==m['frames'][j]['sha256']
                altered=np.zeros((H,W),bool);reflected=visible=0
                for tap in [-.25,.25]:
                    mask,c,v=independent_cover(i,tap,lens,[m0,m1]);altered|=mask;reflected+=c;visible+=v
                native=r['frame_stats'][j]['stats']['photographic_proxies']['reflection']
                assert native['replaced_known_reference_subsamples']==reflected>0
                assert native['receiver_subsamples']==visible
                np.testing.assert_array_equal(pic[~altered].view('u4'),plates[j][~altered].view('u4'))
                receipts.append(dict(frame=i,source_index=ix[i],source_pts=str(pts[ix[i]]),native_rgba_sha256=hsh,
                    exact_original_exterior_pixels=int((~altered).sum()),independent_reflected_subsamples=reflected,native=native))
                im=display(pic);frames.append(np.asarray(im).copy())
                if i in [0,N//2,N-1]:im.save(out/f'native-frame-{i:02}.png')
            print(f'Actual native moving optical reflection verified through frame {first+BATCH-1}',flush=True)
    assert len({r['native_rgba_sha256'] for r in receipts})==N and sha(stock)==ORIGINAL
    dest=out/'native-differential-reflection-motion.mp4'
    enc=['ffmpeg','-v','error','-threads','1','-filter_threads','1','-f','rawvideo','-pix_fmt','rgb24','-s',f'{W}x{H}',
         '-framerate','25','-i','pipe:0','-an','-vf','scale=out_color_matrix=bt709:out_range=tv,format=yuv420p',
         '-c:v','libx264','-threads','2','-preset','fast','-crf','12','-colorspace','bt709','-color_primaries','bt709','-color_trc','iec61966-2-1',
         '-movflags','+faststart','-metadata','comment=bellergy / CC0 stock; actual native virtual reflected geometry on authored mirror surrogate',str(dest)]
    cmd(enc,input=b''.join(p.tobytes() for p in frames))
    streams=json.loads(cmd(['ffprobe','-v','error','-count_frames','-show_entries','stream=codec_name,codec_type,nb_read_frames,width,height,r_frame_rate,duration',
        '-of','json',str(dest)],capture_output=True,text=True).stdout)['streams']
    assert len(streams)==1 and streams[0]['codec_type']=='video' and int(streams[0]['nb_read_frames'])==N and streams[0]['r_frame_rate']=='25/1'
    assert abs(float(streams[0]['duration'])-N/25.)<1e-7
    decoded=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(dest),'-an','-vf','scale=in_color_matrix=bt709:out_range=pc,format=rgb24',
        '-f','rawvideo','pipe:1'],capture_output=True).stdout
    decoded=np.frombuffer(decoded,'u1').reshape(N,H,W,3)
    distinct=len({hashlib.sha256(p.tobytes()).hexdigest() for p in decoded});assert distinct==N
    mae=max(float(np.mean(abs(a.astype('i2')-b.astype('i2')))) for a,b in zip(decoded,frames));assert mae<3.
    proof=dict(binary_sha256=sha(exe),original_sha256=ORIGINAL,source='bellergy / CC0 1.0',
        source_pts_timebase=str(tb),native_frames=N,decoded_distinct_frames=distinct,source_pictures=len(set(ix)),
        mp4_sha256=sha(dest),encoding=streams,display_max_frame_rgb8_mae=mae,
        reflection_provenance='authored ideal flat proxy and black reference; no inferred measured ocean reflectance or hidden scenery',
        frames=receipts)
    (out/'clip-proof.json').write_text(json.dumps(proof,indent=2)+'\n')
    print({k:v for k,v in proof.items() if k!='frames'})


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for key in ['exe','stock','out']:p.add_argument('--'+key,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

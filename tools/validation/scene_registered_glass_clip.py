#!/usr/bin/env python3
"""Optional moving faceted optical sculpture over exact reviewed original
CC0 footage. Native convex geometry at every rational shutter tap, explicit
photo screen and HDR escape, independent convex halfspace camera coverage,
immutable untouched original and silent display-preview verification."""
import argparse
import bisect
import hashlib
import json
import math
from fractions import Fraction
from pathlib import Path
import numpy as np

from scene_registered_composite_stock import display
from scene_registered_cutout_reference import matrix
from scene_registered_glass_reference import authored,local_rays,camera_matrix,ANGLES,C
from scene_registered_glass_stock import escape_dome
from scene_registered_probe_reference import probe_file
from scene_registered_rig_clip import cmd,ORIGINAL
from scene_registered_sequence_reference import Kimo,fname,read,sha,wordsha,write_sequence
from scene_registered_sequence_stock import quat_euler

W,H,N,BATCH=240,135,16,1


def crystal():
    # Eight genuinely planar triangular faces. Unlike rotated triangulated
    # quads these cannot acquire a false nonconvex diagonal through f32
    # world-coordinate rounding.
    p=np.array([[-.83,0,0],[.83,0,0],[0,-.91,0],[0,.91,0],[0,0,-.56],[0,0,.56]],dtype='f4')
    verts=[];faces=[]
    for x in [0,1]:
        for y in [2,3]:
            for z in [4,5]:
                q=p[[x,y,z]].astype(float);n=np.cross(q[1]-q[0],q[2]-q[0])
                if n@q.mean(0)<0:q=q[[0,2,1]];n=-n
                n/=np.linalg.norm(n);t=q[1]-q[0];t/=np.linalg.norm(t)
                first=len(verts);faces.append([first,first+1,first+2])
                verts.extend(dict(position=v.tolist(),normal=n.tolist(),uv=[0,0],tangent=[*t.tolist(),1.]) for v in q)
    return dict(kind='stream',stream=dict(vertices=verts,indices=faces)),np.array([v['position'] for v in verts]),faces


def pose(frame,tap):
    # These are exact authored keys at every rational shutter midpoint;
    # no discrepancy between independently interpolated quaternion rails.
    u=(frame+tap)/(N-1)
    yaw=-18+43*u;roll=-12+19*math.sin(math.pi*u)
    pos=np.array([-.55+1.07*u,-.25+.08*math.sin(2*math.pi*u),3.05])
    y,z=np.deg2rad([yaw,roll])
    ry=np.array([[math.cos(y),0,math.sin(y)],[0,1,0],[-math.sin(y),0,math.cos(y)]])
    rz=np.array([[math.cos(z),-math.sin(z),0],[math.sin(z),math.cos(z),0],[0,0,1]])
    return pos,quat_euler(0,yaw,roll),rz@ry


def occupied(local,points,faces,pos,rotation):
    # Independent convex halfspace interval intersection. Use actual
    # native-representable vertices, not its triangle intersection/BVH.
    d=local@camera_matrix(ANGLES).T
    world=(points.astype('f4')@rotation.astype('f4').T+pos.astype('f4')).astype(float)
    near=np.full(d.shape[:-1],.1);far=np.full_like(near,4e9)
    valid=np.ones_like(near,bool)
    for f in faces:
        a,b,c=world[f];n=np.cross(b-a,c-a);distance=float(n@a)
        den=d@n
        with np.errstate(divide='ignore',invalid='ignore'):t=distance/den
        near=np.where(den<0,np.maximum(near,t),near)
        far=np.where(den>0,np.minimum(far,t),far)
        valid&=(den!=0.)|(distance>=0.)
    return valid&(near<=far)


def run(exe,stock,out):
    assert sha(stock)==ORIGINAL
    out.mkdir(exist_ok=False,parents=True)
    shape,points,faces=crystal()
    values=escape_dome();probe=probe_file(out/'dome.exr',values,4,-11.)
    info=json.loads(cmd(['ffprobe','-v','error','-select_streams','v:0','-read_intervals','%+1.0','-show_entries',
        'stream=time_base:frame=best_effort_timestamp','-of','json',str(stock)],capture_output=True,text=True).stdout)
    tb=Fraction(info['streams'][0]['time_base']);pts=[int(v['best_effort_timestamp'])*tb for v in info['frames']]
    assert pts[0]==0 and all(a<b for a,b in zip(pts,pts[1:])) and pts[-1]>=Fraction(N-1,25)
    ix=[bisect.bisect_right(pts,Fraction(i,25))-1 for i in range(N)]
    raw=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an','-vf',f'scale={W}:{H}:flags=lanczos',
        '-fps_mode','passthrough','-frames:v',str(ix[-1]+1),'-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],capture_output=True).stdout
    pictures=np.frombuffer(raw,'<u2').reshape(ix[-1]+1,H,W,3)
    times=[];pos=[];rot=[]
    for i in range(N):
        for tap in [-.25,.25]:
            times.append((4*i+int(4*tap))/100.)
            p,q,_=pose(i,tap);pos.append(p.tolist());rot.append(q)
    images=[];receipts=[]
    with Kimo(exe=str(exe),timeout=300.) as k:
        for first in range(0,N,BATCH):
            plates=[]
            for i in range(first,first+BATCH):
                q=pictures[ix[i]].astype(float)/65535.
                q=np.where(q<=.04045,q/12.92,((q+.055)/1.055)**2.4).astype('f4')
                plates.append(np.concatenate([q,np.ones((H,W,1),'f4')],-1))
            src=out/f'source-{first:03}';dst=out/f'native-{first:03}'
            m,digest=write_sequence(src,plates,first=first,rate=(25,1))
            a=authored(src,digest,dst,W,H,probe,grid=1,samples=2,rate=(25,1))
            a['scene']['sources']=[shape]
            a['scene']['nodes'][0]['world']=matrix(0,0,3)
            a['animation']=dict(nodes=[dict(node=0,translation=dict(times=times,values=pos),rotation=dict(times=times,values=rot))])
            a['glass'].update(ior=1.5,absorption_per_scene_unit=[.35,.48,.72],max_segments=128,max_absolute_error=1e-5)
            rays,_=local_rays(a)
            res=k.call(C,**a)
            assert res['source_snapshot_sha_verified'] and res['output_words_reopened_verified']
            for row in res['package']['frames']:
                i=row['frame'];j=i-first;pic=read(dst/fname(i),i,(25,1));digest=wordsha(pic)
                assert digest==row['straight_rgba_f32le_sha256'] and sha(dst/fname(i))==row['sha256']
                assert sha(src/fname(i))==m['frames'][j]['sha256']
                mask=np.zeros((H,W),bool);primary=0
                for tap in [-.25,.25]:
                    p,_,r=pose(i,tap);hit=occupied(rays,points,faces,p,r)
                    primary+=int(hit.sum());mask|=hit[...,0,0]
                native=res['frame_stats'][j]['stats']
                assert native['glass_primary_hits']==primary,(i,native['glass_primary_hits'],primary)
                assert native['photo_screen_hits']>0 and native['total_internal_reflections']>0
                np.testing.assert_array_equal(pic[~mask].view('u4'),plates[j][~mask].view('u4'))
                receipts.append(dict(frame=i,source_index=ix[i],source_pts=str(pts[ix[i]]),native_rgba_sha256=digest,
                    independent_exact_exterior_pixels=int((~mask).sum()),independent_primary_hits=primary,native_stats=native))
                im=display(pic);images.append(np.asarray(im).copy())
                if i in [0,N//2,N-1]:im.save(out/f'native-frame-{i:02}.png')
            print(f'Native rotating convex photographic glass checked through exposure {first+BATCH-1}',flush=True)
    assert len({r['native_rgba_sha256'] for r in receipts})==N and sha(stock)==ORIGINAL
    dest=out/'native-photographic-crystal-motion-display.mp4'
    enc=['ffmpeg','-v','error','-threads','1','-filter_threads','1','-f','rawvideo','-pix_fmt','rgb24','-s',f'{W}x{H}',
        '-framerate','25','-i','pipe:0','-an','-vf','pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:black,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p','-c:v','libx264',
        '-threads','2','-preset','fast','-crf','12','-colorspace','bt709','-color_primaries','bt709','-color_trc','iec61966-2-1',
        '-movflags','+faststart','-metadata','comment=bellergy / CC0 stock; actual native Kimo glass geometry and authored photo projection',str(dest)]
    cmd(enc,input=b''.join(p.tobytes() for p in images))
    streams=json.loads(cmd(['ffprobe','-v','error','-count_frames','-show_entries','stream=codec_name,codec_type,nb_read_frames,width,height,r_frame_rate,duration',
        '-of','json',str(dest)],capture_output=True,text=True).stdout)['streams']
    assert len(streams)==1 and streams[0]['codec_type']=='video' and int(streams[0]['nb_read_frames'])==N and streams[0]['r_frame_rate']=='25/1'
    assert abs(float(streams[0]['duration'])-N/25.)<1e-7
    assert (streams[0]['width'],streams[0]['height'])==(W,H+1)
    decoded=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(dest),'-an','-vf','scale=in_color_matrix=bt709:out_range=pc,format=rgb24',
        '-f','rawvideo','pipe:1'],capture_output=True).stdout
    decoded=np.frombuffer(decoded,'u1').reshape(N,H+1,W,3)[:,:H]
    distinct=len({hashlib.sha256(p.tobytes()).hexdigest() for p in decoded});assert distinct==N
    mae=max(float(np.mean(abs(p.astype('i2')-q.astype('i2')))) for p,q in zip(decoded,images));assert mae<3.
    report=dict(binary_sha256=sha(exe),source='bellergy / CC0 1.0',original_sha256=ORIGINAL,source_pts_timebase=str(tb),
        native_frames=N,decoded_distinct_frames=distinct,source_pictures=len(set(ix)),mp4_sha256=sha(dest),encoding=streams,
        display_max_frame_rgb8_mae=mae,native_raster=[W,H],display_padding_bottom_px=1,photo_projection='explicit artist-authored plane and exterior HDR, no inferred background',
        frames=receipts)
    (out/'clip-proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print({k:v for k,v in report.items() if k!='frames'})


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for key in ['exe','stock','out']:p.add_argument('--'+key,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

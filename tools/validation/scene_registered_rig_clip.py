#!/usr/bin/env python3
"""Optional silent 32-frame Kimo-native animated sculpture clip. True original
source timestamps select the preceding photograph at missing ticks; every
CG picture is rendered from actual editable DQ rig and exact shutter taps.
Optional compact calibrated-camera clip keeps the same unwarped source raster."""
import argparse,bisect,copy,hashlib,json,subprocess
from pathlib import Path
from fractions import Fraction
import numpy as np
from scene_registered_rig_stock import paint,authored
from scene_registered_probe_reference import probe_file
from scene_registered_sequence_reference import Kimo,sha,write_sequence,read,fname,wordsha
from scene_registered_sequence_stock import quat_euler
from scene_registered_composite_stock import display
C='render_scene3d_registered_composite_sequence'
W,H,N,BATCH=480,270,32,4
ORIGINAL='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb'

def cmd(args,**kw):return subprocess.run(args,check=True,**kw)

def author_motion(a):
    times=[-.07,.22,.47,.75,1.,1.34]
    for joint in a['scene']['sources'][0]['skin']['joints'][1:]:
        sign=-1 if joint['id'].startswith('left') else 1
        tip=joint['id'].endswith('_tip')
        angles=[17,-21,18,-22,20,-13] if tip else [42,-35,31,-37,36,-24]
        z=[4,-8,7,-9,6,-4] if tip else [-8,13,-10,14,-7,12]
        joint['keys']=[dict(time=t,local=dict(joint['bind_local'],rotation=quat_euler(sign*3 if tip else 0,sign*angle,sign*zz))) for t,angle,zz in zip(times,angles,z)]
    a['scene']['sources'][0]['skin']['morphs'][0]['keys']=[dict(time=t,weight=w) for t,w in zip(times,[.15,.8,.2,.85,.17,.75])]
    a['animation']['nodes']=[]
    for i,n in enumerate(a['scene']['nodes']):
        base=np.array(n['world']);pos=base[:3,3]
        move=1. if i<3 else .35
        offsets=[[x*move,y*move,0.] for x,y in zip([-.16,-.10,.01,.13,.21,.32],[-.05,.015,.065,-.02,-.08,-.02])]
        a['animation']['nodes'].append(dict(node=i,translation=dict(times=times,values=[(pos+o).tolist() for o in offsets]),
            rotation=dict(times=[0.],values=[quat_euler(0,0,-5. if i%3!=2 else 0.)]),
            scale=dict(times=[0.],values=[np.linalg.norm(base[:3,:3],axis=0).tolist()])))
    a['options']['pixel_grid']=1
    return a

def run(exe,stock,out,calibrated=False):
    w,h,n,batch=(384,216,20,4) if calibrated else (W,H,N,BATCH)
    from scene_registered_lens_reference import apply,calibration
    assert sha(stock)==ORIGINAL;out.mkdir(exist_ok=False,parents=True);texture=paint(out)
    d=np.zeros((8,16,3),'f4');d[4:6,8:10]=[9.,5.5,3.5];d[4:6,4:6]=[2.7,6.,13.]
    probe=probe_file(out/'dome.exr',d,4,8.5)
    info=json.loads(cmd(['ffprobe','-v','error','-select_streams','v:0','-read_intervals','%+1.5','-show_entries',
        'stream=time_base:frame=best_effort_timestamp','-of','json',str(stock)],capture_output=True,text=True).stdout)
    tb=Fraction(info['streams'][0]['time_base']);pts=[int(v['best_effort_timestamp'])*tb for v in info['frames']]
    assert pts[0]==0 and all(a<b for a,b in zip(pts,pts[1:])) and pts[-1]>=Fraction(n-1,25)
    ix=[bisect.bisect_right(pts,Fraction(i,25))-1 for i in range(n)];latest=ix[-1]
    raw=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an','-vf',f'scale={w}:{h}:flags=lanczos',
             '-fps_mode','passthrough','-frames:v',str(latest+1),'-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],capture_output=True).stdout
    images=np.frombuffer(raw,'<u2').reshape(latest+1,h,w,3);frames=[];audit=[];batches=[]
    with Kimo(exe=str(exe),timeout=300.) as k:
        for first in range(0,n,batch):
            plates=[]
            for i in range(first,first+batch):
                p=images[ix[i]].astype(float)/65535.
                p=np.where(p<=.04045,p/12.92,((p+.055)/1.055)**2.4).astype('f4')
                plates.append(np.concatenate([p,np.ones((h,w,1),'f4')],-1))
            src=out/f'source-{first:03}';dst=out/f'native-{first:03}';_,digest=write_sequence(src,plates,first=first,rate=(25,1))
            a=author_motion(authored(src,digest,dst,texture,probe))
            if calibrated:
                camera=a['scene']['camera'];model=calibration(w,h,h*(camera['focal_length']/camera['sensor_height']))
                a=apply(a,model)
            r=k.call(C,**a)
            if calibrated:
                st=r['calibrated_lens_stats'];assert st['stored_samples']==w*h and st['max_inverse_error_bound_px']<=1e-7
            assert r['output_words_reopened_verified'] and r['source_snapshot_sha_verified']
            assert r['articulated_stats']['actual']['posed_stream_builds']==batch*2
            batches.append(dict(first=first,ray_plan=r['planned_rays'],traversal_work=r['actual_traversal_work'],articulation=r['articulated_stats'],lens=r.get('calibrated_lens_stats')))
            for row in r['package']['frames']:
                i=row['frame'];p=read(dst/fname(i),i,(25,1));hsh=wordsha(p)
                assert hsh==row['straight_rgba_f32le_sha256'] and sha(dst/fname(i))==row['sha256']
                untouched=int(np.all(p.view('u4')==plates[i-first].view('u4'),axis=-1).sum())
                assert untouched==r['frame_stats'][i-first]['stats']['unchanged_pixels']
                audit.append(dict(record=i,source_index=ix[i],source_pts=str(pts[ix[i]]),source_rgba_sha256=wordsha(plates[i-first]),native_rgba_sha256=hsh,untouched_original_pixels=untouched))
                u=np.asarray(display(p));frames.append(u.copy())
                if i in [0,n//4,n//2,3*n//4,n-1]:display(p).save(out/f'native-frame-{i:02}.png')
            print(f'Native articular exposure rendered through frame {first+batch-1}',flush=True)
    assert len({v['native_rgba_sha256'] for v in audit})==n
    dest=out/('calibrated-manta-20-native-frames.mp4' if calibrated else 'kinetic-manta-32-native-frames.mp4')
    enc=['ffmpeg','-v','error','-threads','1','-filter_threads','1','-f','rawvideo','-pix_fmt','rgb24','-video_size',f'{w}x{h}','-framerate','25','-i','pipe:0',
        '-an','-vf','scale=out_color_matrix=bt709:out_range=tv,format=yuv420p','-c:v','libx264','-threads','2','-preset','fast','-crf','12','-colorspace','bt709',
        '-color_primaries','bt709','-color_trc','iec61966-2-1','-movflags','+faststart','-metadata','comment=Original aerial stock bellergy / CC0 1.0; actual native Kimo articulated CGI.',str(dest)]
    with subprocess.Popen(enc,stdin=subprocess.PIPE) as encoder:
        for p in frames:encoder.stdin.write(p.tobytes())
        encoder.stdin.close();assert encoder.wait()==0
    streams=json.loads(cmd(['ffprobe','-v','error','-count_frames','-show_entries','stream=codec_name,codec_type,nb_read_frames,width,height,r_frame_rate,duration',
        '-of','json',str(dest)],capture_output=True,text=True).stdout)['streams']
    assert len(streams)==1 and streams[0]['codec_type']=='video' and int(streams[0]['nb_read_frames'])==n and streams[0]['r_frame_rate']=='25/1'
    assert abs(float(streams[0]['duration'])-n/25.)<1e-6
    decoded=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(dest),'-an','-vf','scale=in_color_matrix=bt709:out_range=pc,format=rgb24',
        '-f','rawvideo','pipe:1'],capture_output=True).stdout
    decoded=np.frombuffer(decoded,'u1').reshape(n,h,w,3);distinct=len({hashlib.sha256(p.tobytes()).hexdigest() for p in decoded})
    assert distinct==n
    errors=[float(np.mean(abs(x.astype('i2')-y.astype('i2')))) for x,y in zip(decoded,frames)];assert max(errors)<3.
    assert sha(stock)==ORIGINAL
    report=dict(calibrated=calibrated,calibration=(model if calibrated else None),calibration_provenance=('authored model, not measured from source' if calibrated else None),binary_sha256=sha(exe),original_sha256=ORIGINAL,source='bellergy / CC0 1.0',rate=[25,1],size=[w,h],distinct_native=n,distinct_decoded=distinct,source_timebase=str(tb),
        source_picture_count=len(set(ix)),preceding_photo_holds=[i for i in range(1,n) if ix[i]==ix[i-1]],source_native_mapping=audit,
        batch_receipts=batches,mp4_sha256=sha(dest),encoding=streams,display_max_frame_mae_u8=max(errors))
    (out/'clip-proof.json').write_text(json.dumps(report,indent=2)+'\n');print({k:v for k,v in report.items() if k not in ['source_native_mapping','batch_receipts']})

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    p.add_argument('--calibrated',action='store_true',help='20-frame authored calibrated-camera study')
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve(),a.calibrated)

#!/usr/bin/env python3
"""Optional short silent demonstration of real-mesh camera holdout and
native articulated CGI. Actual original source timestamps, explicit static
authored proxy, and complete original-word/EXR/decoded-video checks."""
import argparse
import bisect
import hashlib
import json
import subprocess
from fractions import Fraction
from pathlib import Path

import numpy as np
from scene_registered_composite_stock import display
from scene_registered_cutout_reference import matrix
from scene_registered_lens_reference import apply, calibration
from scene_registered_probe_reference import probe_file
from scene_registered_proxy_stock import authored_island, island_coverage
from scene_registered_rig_clip import author_motion, cmd, ORIGINAL
from scene_registered_rig_stock import authored, paint
from scene_registered_sequence_reference import Kimo, fname, mat, read, sha, wordsha, write_sequence

W,H,N,BATCH=320,180,16,4
C='render_scene3d_registered_composite_sequence'


def run(exe,stock,out):
    assert sha(stock)==ORIGINAL
    out.mkdir(exist_ok=False,parents=True)
    texture=paint(out)
    dome=np.zeros((8,16,3),'f4');dome[4:6,8:10]=[9.,5.5,3.5];dome[4:6,4:6]=[2.7,6.,13.]
    probe=probe_file(out/'dome.exr',dome,4,8.5)
    info=json.loads(cmd(['ffprobe','-v','error','-select_streams','v:0','-read_intervals','%+1.0','-show_entries',
        'stream=time_base:frame=best_effort_timestamp','-of','json',str(stock)],capture_output=True,text=True).stdout)
    tb=Fraction(info['streams'][0]['time_base']);pts=[int(v['best_effort_timestamp'])*tb for v in info['frames']]
    assert pts[0]==0 and all(a<b for a,b in zip(pts,pts[1:])) and pts[-1]>=Fraction(N-1,25)
    ix=[bisect.bisect_right(pts,Fraction(i,25))-1 for i in range(N)]
    raw=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an','-vf',f'scale={W}:{H}:flags=lanczos',
        '-fps_mode','passthrough','-frames:v',str(ix[-1]+1),'-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],capture_output=True).stdout
    images=np.frombuffer(raw,'<u2').reshape(ix[-1]+1,H,W,3)
    frames=[];receipts=[];lens=calibration(W,H,H/.73)
    mesh,points,faces=authored_island(lens);coverage=island_coverage(lens,points,faces,1)
    hold=coverage==1;assert hold.sum()>1500
    with Kimo(exe=str(exe),timeout=300.) as k:
        for first in range(0,N,BATCH):
            plates=[]
            for i in range(first,first+BATCH):
                s=images[ix[i]].astype(float)/65535.
                p=np.where(s<=.04045,s/12.92,((s+.055)/1.055)**2.4).astype('f4')
                plates.append(np.concatenate([p,np.ones((H,W,1),'f4')],-1))
            src=out/f'source-{first:03}';dst=out/f'native-{first:03}'
            m,digest=write_sequence(src,plates,first=first,rate=(25,1))
            a=authored(src,digest,dst,texture,probe)
            for node in a['scene']['nodes']:node['world'][1][3]-=.86
            a=apply(author_motion(a),lens)
            s=a['scene'];idx=len(s['nodes'])
            s['nodes'].append(dict(source=len(s['sources']),material=len(s['materials']),world=matrix(0,0,0)))
            s['sources'].append(mesh);s['materials'].append(dict(mat(),albedo=[0]*3,double_sided=True))
            a['photographic_proxies']=dict(include_planar_receiver=True,nodes=[dict(node=idx,role='holdout')])
            r=k.call(C,**a)
            assert r['source_snapshot_sha_verified'] and r['output_words_reopened_verified']
            assert r['articulated_stats']['actual']['posed_stream_builds']==BATCH*2
            for row in r['package']['frames']:
                i=row['frame'];j=i-first;p=read(dst/fname(i),i,(25,1));hsh=wordsha(p)
                assert hsh==row['straight_rgba_f32le_sha256'] and sha(dst/fname(i))==row['sha256']
                assert sha(src/fname(i))==m['frames'][j]['sha256']
                st=r['frame_stats'][j]['stats'];proxy=st['photographic_proxies']
                assert proxy['mesh_holdout_subsamples']==int(hold.sum())*a['shutter']['samples']
                np.testing.assert_array_equal(p[hold].view('u4'),plates[j][hold].view('u4'))
                unchanged=int(np.all(p.view('u4')==plates[j].view('u4'),axis=-1).sum())
                assert unchanged==st['unchanged_pixels']
                receipts.append(dict(frame=i,original_source_index=ix[i],original_source_pts=str(pts[ix[i]]),
                    native_rgba_sha256=hsh,original_rgba_sha256=wordsha(plates[j]),exact_holdout_pixels=int(hold.sum()),
                    exact_original_pixels=unchanged,actual_held_out_exposure_samples=proxy['mesh_holdout_subsamples']))
                v=display(p);frames.append(np.asarray(v).copy())
                if i in [0,N//2,N-1]:v.save(out/f'native-frame-{i:02}.png')
            print(f'Native holdout and articulated CGI checked through frame {first+BATCH-1}',flush=True)
    assert len({r['native_rgba_sha256'] for r in receipts})==N and sha(stock)==ORIGINAL
    dest=out/'native-photographic-holdout-motion.mp4'
    enc=['ffmpeg','-v','error','-threads','1','-filter_threads','1','-f','rawvideo','-pix_fmt','rgb24','-s',f'{W}x{H}',
         '-framerate','25','-i','pipe:0','-an','-vf','scale=out_color_matrix=bt709:out_range=tv,format=yuv420p',
         '-c:v','libx264','-threads','2','-preset','fast','-crf','12','-colorspace','bt709','-color_primaries','bt709',
         '-color_trc','iec61966-2-1','-movflags','+faststart','-metadata','comment=bellergy / CC0 stock; authored Kimo real proxy and native articulated CGI',str(dest)]
    cmd(enc,input=b''.join(f.tobytes() for f in frames))
    streams=json.loads(cmd(['ffprobe','-v','error','-count_frames','-show_entries','stream=codec_name,codec_type,nb_read_frames,width,height,r_frame_rate,duration',
        '-of','json',str(dest)],capture_output=True,text=True).stdout)['streams']
    assert len(streams)==1 and streams[0]['codec_type']=='video' and int(streams[0]['nb_read_frames'])==N
    assert streams[0]['r_frame_rate']=='25/1' and abs(float(streams[0]['duration'])-N/25.)<1e-7
    decoded=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(dest),'-an','-vf','scale=in_color_matrix=bt709:out_range=pc,format=rgb24',
        '-f','rawvideo','pipe:1'],capture_output=True).stdout
    decoded=np.frombuffer(decoded,'u1').reshape(N,H,W,3)
    distinct=len({hashlib.sha256(p.tobytes()).hexdigest() for p in decoded});assert distinct==N
    errors=[float(np.mean(abs(x.astype('i2')-y.astype('i2')))) for x,y in zip(decoded,frames)]
    assert max(errors)<3.
    report=dict(binary_sha256=sha(exe),original_sha256=ORIGINAL,source='bellergy / CC0 1.0',
        source_pts_timebase=str(tb),native_frames=N,decoded_distinct_frames=distinct,source_pictures=len(set(ix)),
        mp4_sha256=sha(dest),encoding=streams,display_max_frame_rgb8_mae=max(errors),
        static_proxy_provenance='artist-authored static silhouette/depth; not recovered/tracked photography',
        independently_covered_pixels=int(hold.sum()),frames=receipts)
    (out/'clip-proof.json').write_text(json.dumps(report,indent=2)+'\n')
    print({k:v for k,v in report.items() if k!='frames'})


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for key in ['exe','stock','out']:p.add_argument('--'+key,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

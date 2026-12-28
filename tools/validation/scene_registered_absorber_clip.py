#!/usr/bin/env python3
"""Original silent CC0 source -> 48 distinct native registered CGI EXR frames
at real 25 fps. MP4 is a display encoding of native renders, not a synthetic
preview or an interpolated three-frame proof. No music or retiming."""
import argparse,hashlib,json,subprocess
from pathlib import Path
import numpy as np
from scene_registered_absorber_stock import authored_gel,authored
from scene_registered_absorber_reference import C
from scene_registered_sequence_reference import Kimo,sha,write_sequence,read,fname,wordsha
from scene_registered_composite_stock import display

ORIGINAL='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb'
W,H,N,BATCH=640,360,48,8
def cmd(args,**kw):
    return subprocess.run(args,check=True,**kw)

def run(exe,stock,out):
    assert sha(stock)==ORIGINAL
    out.mkdir(exist_ok=False,parents=True);tex=authored_gel(out)
    dest=out/'kimo-optical-medallion-48-native-frames.mp4'
    source=['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an','-vf',f'scale={W}:{H}:flags=lanczos','-frames:v',str(N),'-pix_fmt','rgb48le','-f','rawvideo','pipe:1']
    enc=['ffmpeg','-v','error','-threads','1','-filter_threads','1','-f','rawvideo','-pix_fmt','rgb24','-video_size',f'{W}x{H}','-framerate','25','-i','pipe:0','-an','-vf','scale=out_color_matrix=bt709:out_range=tv,format=yuv420p','-c:v','libx264','-threads','2','-preset','fast','-crf','14','-colorspace','bt709','-color_primaries','bt709','-color_trc','iec61966-2-1','-movflags','+faststart','-metadata','comment=Actual native Kimo registered optical-sheet renders. Original aerial plate by bellergy, CC0 1.0.',str(dest)]
    info=dict(binary_sha256=sha(exe),source_original_sha256=ORIGINAL,source_credit='bellergy / CC0 1.0',native_size=[W,H],
              native_spatial_grid=1,native_shutter='instantaneous center',rate=[25,1],native_frames=[],batches=[])
    ref={}
    with subprocess.Popen(source,stdout=subprocess.PIPE) as dec,subprocess.Popen(enc,stdin=subprocess.PIPE) as writer,Kimo(exe=str(exe),timeout=300.) as k:
        for first in range(0,N,BATCH):
            plates=[]
            for i in range(BATCH):
                raw=dec.stdout.read(W*H*6)
                if len(raw)!=W*H*6:raise ValueError('Incomplete original frame')
                p=np.frombuffer(raw,'<u2').reshape(H,W,3).astype('f8')/65535.
                p=np.where(p<=.04045,p/12.92,((p+.055)/1.055)**2.4).astype('f4')
                plates.append(np.concatenate([p,np.ones((H,W,1),'f4')],axis=-1))
            src=out/f'reviewed-{first:03}';dst=out/f'native-exr-{first:03}'
            _,dg=write_sequence(src,plates,first=first,rate=(25,1));del plates
            a=authored(src,dg,dst,tex);a['options']['pixel_grid']=1
            a['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
            times=[0.,(N-1)/25.]
            # An actual 1.88-second animated sweep. Original photographed
            # frames advance at their native cadence; no cloned plate frame.
            for track in a['animation']['nodes']:
                track['translation']['times']=times;track['rotation']['times']=times
                track['translation']['values']=[[-.42,.12,4.1],[.89,.47,4.1]]
            r=k.call(C,**a);assert r['source_snapshot_sha_verified'] and r['output_words_reopened_verified']
            info['batches'].append(dict(first=first,manifest_sha256=r['package']['manifest_sha256'],
                planned_rays=r['planned_rays'],actual_traversal_work=r['actual_traversal_work']))
            for row in r['package']['frames']:
                frame=row['frame'];p=read(dst/fname(frame),frame,(25,1))
                digest=wordsha(p);assert digest==row['straight_rgba_f32le_sha256'] and sha(dst/fname(frame))==row['sha256']
                u=np.asarray(display(p));writer.stdin.write(u.tobytes())
                if frame in (0,N//2,N-1):ref[frame]=u.copy()
                info['native_frames'].append(dict(frame=frame,scene_linear_rgba_sha256=digest,display_rgb_sha256=hashlib.sha256(u.tobytes()).hexdigest()))
            print('Rendered native through frame',first+BATCH-1,flush=True)
        assert dec.stdout.read(1)==b'';assert dec.wait()==0
        writer.stdin.close();assert writer.wait()==0
    assert len(info['native_frames'])==len({r['scene_linear_rgba_sha256'] for r in info['native_frames']})==N
    probe=json.loads(cmd(['ffprobe','-v','error','-count_frames','-show_entries','stream=codec_name,codec_type,nb_read_frames,width,height,r_frame_rate,duration','-of','json',str(dest)],capture_output=True,text=True).stdout)['streams']
    assert len(probe)==1 and probe[0]['codec_type']=='video' and probe[0]['r_frame_rate']=='25/1' and int(probe[0]['nb_read_frames'])==N
    assert abs(float(probe[0]['duration'])-N/25.)<1e-5
    dec=cmd(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(dest),'-an','-vf','scale=in_color_matrix=bt709:out_range=pc,format=rgb24','-f','rawvideo','pipe:1'],capture_output=True)
    frames=np.frombuffer(dec.stdout,np.uint8).reshape(N,H,W,3)
    info['display_encoding']=probe;info['mp4_sha256']=sha(dest)
    info['decoded_all_frames_distinct']=len({hashlib.sha256(v.tobytes()).hexdigest() for v in frames})==N
    assert info['decoded_all_frames_distinct']
    info['decoded_first_middle_last_rgb_mae']={str(i):float(np.mean(abs(frames[i].astype('i2')-u.astype('i2')))) for i,u in ref.items()}
    assert max(info['decoded_first_middle_last_rgb_mae'].values())<3
    (out/'clip-proof.json').write_text(json.dumps(info,indent=2)+'\n');print(probe,flush=True)
if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

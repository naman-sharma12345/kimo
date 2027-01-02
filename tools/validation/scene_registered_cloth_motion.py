#!/usr/bin/env python3
"""Optional one-second silent native cloth motion on original CC0 stock.
The independently solved and ray-verified twelve exact native FLOAT32 frames
are encoded with display-only conversion (no synthetic frames or soundtrack)."""
import argparse,hashlib,json,shutil,subprocess
from pathlib import Path
import numpy as np
import OpenEXR
from scene_registered_sequence_reference import Kimo,mat,write_sequence,sha,verify_package
from scene_registered_composite_stock import display
from scene_hdr_studio_study import world
from scene_registered_cloth_reference import C,source,config,solve,scene_for,authored,compare_cache,expected_stream,coverage

RATE=(12,1);COUNT=12;W,H=240,136
SOURCE_SHA='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb'


def original_frames(stock):
    assert sha(stock)==SOURCE_SHA
    raw=subprocess.run(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an',
        '-vf',f'fps={RATE[0]},scale={W}:{H}:flags=lanczos','-frames:v',str(COUNT),'-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],
        check=True,capture_output=True).stdout
    p=np.frombuffer(raw,dtype='<u2').reshape(COUNT,H,W,3).astype(float)/65535.
    linear=np.where(p<=.04045,p/12.92,((p+.055)/1.055)**2.4).astype('f4')
    return [np.concatenate([f,np.ones((H,W,1),'f4')],axis=-1) for f in linear]


def run(exe,stock,out):
    if shutil.disk_usage(out.parent).free<1_200_000_000:
        raise RuntimeError('preserve at least 1.2 GB workspace free before optional motion evidence')
    out.mkdir(exist_ok=False);plates=original_frames(stock);src=out/'reviewed-motion-stock'
    manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    nx,ny=8,5;geo=source(nx,ny,(-1.25,1.25,-.625,.625));cfg=config(geo,nx,start=0,steps=16)
    cfg.update(surface_density=.55,wind_velocity=[.5,0.,3.],gravity=[0.,5.,0.],velocity_damping_per_second=.6,
        bend_compliance=.006,plane=None)
    cfg['pins']=[dict(vertex=j*(nx+1),keys=[dict(tick=0,position=geo['stream']['vertices'][j*(nx+1)]['position'])]) for j in range(ny+1)]
    scene=scene_for(geo,world(.4,-.05,4.1,8.,-32.,-10.,[1.,1.,1.]))
    scene['materials']=[dict(mat(),albedo=[.78,.25,.055],metallic=0.,roughness=.64,double_sided=True)]
    scene['lights'][0]['radiance']=[3.1,2.7,2.]
    a=authored(src,digest,out/'native-motion',W,H,scene,cfg,rate=RATE,samples=1,grid=1,calibrated=False)
    ticks=list(range(0,COUNT*16,16));ind=solve(geo,cfg,RATE,ticks)
    with Kimo(exe=str(exe),timeout=300.) as k:
        cache,cm=compare_cache(k,scene,cfg,RATE,ticks,ind)
        native=k.call(C,**a)
        pics,replay=verify_package(k,native,Path(a['output_dir']),plates,manifest,first=0,rate=RATE)
    report=[];rest_mask=None
    hashes={q['tick']:q['receipt']['stream_sha256'] for q in cache['samples']}
    assert len(set(hashes.values()))==COUNT
    for q in native['cloth_stats']['simulation']['samples']:assert hashes[q['tick']]==q['stream_sha256']
    for i,(t,p,photo) in enumerate(zip(ticks,pics,plates)):
        stream=expected_stream(geo,ind[0][t]['positions']);cov=coverage(a,stream,W,H)
        st=native['frame_stats'][i]['stats'];assert st['foreground_subsamples']==int(cov['fg'].sum())
        assert st['receiver_blocked_rays']==int(cov['blocks'].sum())
        np.testing.assert_array_equal(p[~cov['mask']].view('u4'),photo[~cov['mask']].view('u4'))
        if rest_mask is None:rest_mask=cov['fg'].copy()
        report.append(dict(frame=i,tick=t,foreground=int(cov['fg'].sum()),blocked_receiver=int(cov['blocks'].sum()),
            exterior_exact_pixels=int((~cov['mask']).sum()),changed_silhouette_vs_rest=int(np.count_nonzero(rest_mask!=cov['fg'])),
            actual_stream_sha256=hashes[t],actual_native_frame_sha256=hashlib.sha256(p.tobytes()).hexdigest()))
    assert report[-1]['changed_silhouette_vs_rest']>200
    assert all(q['foreground']>0 and q['blocked_receiver']>0 for q in report)
    assert len({q['actual_native_frame_sha256'] for q in report})==COUNT
    assert sha(src/'manifest.json')==digest and sha(stock)==SOURCE_SHA
    assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    data=b''.join(np.array(display(p)).tobytes() for p in pics)
    mp4=out/'native-cloth-motion-silent.mp4'
    subprocess.run(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-f','rawvideo','-pixel_format','rgb24',
        '-video_size',f'{W}x{H}','-framerate',str(RATE[0]),'-i','pipe:0','-an','-vf',f'scale={W*2}:{H*2}:flags=lanczos',
        '-c:v','libx264','-threads','1','-crf','15','-pix_fmt','yuv420p','-movflags','+faststart',str(mp4)],
        input=data,check=True)
    probe=json.loads(subprocess.check_output(['ffprobe','-v','error','-count_frames','-show_streams','-show_format','-of','json',str(mp4)]))
    assert len(probe['streams'])==1
    video=probe['streams'][0]
    assert video['codec_type']=='video' and video['nb_read_frames']==str(COUNT) and video['width']==W*2 and video['height']==H*2
    assert abs(float(probe['format']['duration'])-COUNT/RATE[0])<.001 and video['avg_frame_rate']=='12/1'
    decoded=subprocess.check_output(['ffmpeg','-v','error','-threads','1','-i',str(mp4),'-pix_fmt','rgb24','-f','rawvideo','pipe:1'])
    d=np.frombuffer(decoded,'u1').reshape(COUNT,H*2,W*2,3)
    assert len({hashlib.sha256(f.tobytes()).digest() for f in d})==COUNT
    summary=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',original_source_sha256=SOURCE_SHA,
        source_url='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',source_manifest_sha256=digest,
        source_derivative='FFmpeg fps=12, Lanczos 240x136, RGB16 then declared sRGB inverse to scene-linear FLOAT32',
        actual_frames=report,native_simulation=cm,timeline=replay,mp4_sha256=sha(mp4),encoded_dimensions=[W*2,H*2],
        duration_seconds=float(probe['format']['duration']),encoded_distinct_frames=COUNT,contains_audio=False,
        scope='authored pinned cloth, force, camera, light and receiver; no inferred physical photograph scene or self collision; display clamp/scale/encode only')
    (out/'motion-proof.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for k in ('exe','stock','out'):p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

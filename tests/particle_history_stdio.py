#!/usr/bin/env python3
"""Native red/green for a real decoded alpha-video particle history window.
Original FFV1 RGBA 128×72 CFR media. Same authored project, export the frame
as part of a history-containing range or from a fresh late one-frame range.
Known colored source silhouettes + visible particles independently witness
the historical position. Run only in exclusive QA slot.
"""
import argparse,hashlib,json,os,struct,subprocess,sys,time
from pathlib import Path
from unittest.mock import patch
W,H,FPS=128,72,24
INDEX=12
T=INDEX/FPS
SOURCE_FRAMES=48
RECT_W,RECT_H,RECT_Y=14,18,27
def sha(p):
    h=hashlib.sha256()
    with open(p,'rb') as f:
        for q in iter(lambda:f.read(1024*1024),b''):h.update(q)
    return h.hexdigest()
def rect_x(i): return min(100,8+5*i)
def source(out):
    path=out/'moving-silhouette.mkv'
    frames=bytearray(W*H*4*SOURCE_FRAMES)
    # Constant purple/blue foreground; alpha channel describes the moving
    # plate. Empty RGBA pixels are exactly zero. No music or copied footage.
    for i in range(SOURCE_FRAMES):
        x=rect_x(i)
        for y in range(RECT_Y,RECT_Y+RECT_H):
            lo=((i*H+y)*W+x)*4
            frames[lo:lo+RECT_W*4]=bytes([24,42,190,255])*RECT_W
    q=subprocess.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-threads','1',
        '-f','rawvideo','-pix_fmt','rgba','-s',f'{W}x{H}','-r',str(FPS),'-i','-',
        '-an','-c:v','ffv1','-level','3','-pix_fmt','bgra','-threads','1',str(path)],
        input=frames,check=True,timeout=20)
    probe=json.loads(subprocess.check_output(['ffprobe','-v','error','-select_streams','v:0',
        '-show_streams','-of','json',str(path)],timeout=10))['streams'][0]
    assert probe['codec_name']=='ffv1' and probe['width']==W and probe['height']==H and probe['pix_fmt']=='bgra',probe
    raw=subprocess.check_output(['ffmpeg','-v','error','-threads','1','-i',str(path),'-pix_fmt','rgba',
                                 '-threads','1','-f','rawvideo','-'],timeout=20)
    assert raw==frames,'source alpha video is not independently lossless'
    return path,{'sha256':sha(path),'codec':probe['codec_name'],'pix_fmt':probe['pix_fmt'],
        'frames':SOURCE_FRAMES,'decoded_source_sha256':hashlib.sha256(raw).hexdigest()}
def read_png(path):
    raw=subprocess.check_output(['ffmpeg','-v','error','-threads','1','-i',str(path),
        '-pix_fmt','rgba64le','-threads','1','-f','rawvideo','-'],timeout=15)
    assert len(raw)==W*H*8
    return raw
def export(c,folder,start,end):
    folder.mkdir(parents=True)
    st=time.monotonic()
    q=c('export_alpha',path=str(folder/'f_%04d.png'),format='png16',start=start,end=end,audio=False)
    ms=(time.monotonic()-st)*1000
    n=round((end-start)*FPS)
    assert abs(q['duration']-n/FPS)<1e-7,q
    files=sorted(folder.glob('f_*.png'))
    assert len(files)==n,files
    raw=read_png(files[-1]);(folder/'selected.rgba64le').write_bytes(raw)
    return raw,ms
def witness(raw):
    # Distinct yellow particles rather than purple source media.
    points=[(i%W,i//W) for i,v in enumerate(struct.iter_unpack('<4H',raw))
            if v[0]>48000 and v[1]>48000 and v[2]<10000 and v[3]>30000]
    return {'sha256':hashlib.sha256(raw).hexdigest(),'particle_pixel_count':len(points),
            'x_min':min((p[0] for p in points),default=None),'x_max':max((p[0] for p in points),default=None),
            'x_mean':sum(p[0] for p in points)/len(points) if points else None,
            'left_pixels':sum(p[0]<45 for p in points)}
def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('binary',type=Path);p.add_argument('--repo',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    p.add_argument('--expect-clamp',action='store_true');p.add_argument('--mem-mb',type=int,default=2048)
    p.add_argument('--expected-reference-sha',help='Expected selected RGBA16 bytes SHA-256 from the validated full-range native control')
    p.add_argument('--named',action='store_true',help='Use an actual named graph mask driven by the original media')
    o=p.parse_args();sys.path.insert(0,str(o.repo.resolve()/'examples'))
    from mcp_client import Kimo
    out=o.out.resolve();out.mkdir(parents=True);exe=o.binary.resolve()
    plate,src=source(out)
    env={'KIMO_THREADS':'1','KIMO_MEM_MB':str(o.mem_mb),'KIMO_INLINE_IMAGES':'0','KIMO_OBSERVE':'off',
         'KIMO_SPECTATOR':'off','KIMO_AUTO_PROXY':'off'}
    scene=out/'history.kimo'
    with patch.dict(os.environ,env),Kimo(str(exe),timeout=35) as k:
        c=k.call;info=c('kimo_info')
        c('project_set',width=W,height=H,fps=FPS,render_quality='current')
        asset=c('import_media',path=str(plate))['asset_id'];track=c('add_track')['track_id']
        clip=c('add_clip',track_id=track,source_type='media',asset_id=asset,start=0,duration=SOURCE_FRAMES/FPS)['clip_id']
        control,ctrl_ms=export(c,out/'source-control',T,T+1/FPS)
        opaque=[i for i,pixel in enumerate(struct.iter_unpack('<4H',control)) if pixel[3]>65000]
        expected=[y*W+x for y in range(RECT_Y,RECT_Y+RECT_H) for x in range(rect_x(INDEX),rect_x(INDEX)+RECT_W)]
        assert opaque==expected,('actual source alpha control failed',len(opaque),expected[:6],opaque[:6])
        if o.named:
            source_id=clip
            track=c('add_track')['track_id']
            clip=c('add_clip',track_id=track,source_type='solid',color=[24/255,42/255,190/255],
                   start=0,duration=2)['clip_id']
            c('add_vfx_graph',clip_id=clip,mix=1,fade=0,hide_inputs=True,
              clip_inputs={'m':source_id},graph={'nodes':[{'id':'m','type':'input'},
                  {'id':'out','type':'mask_apply','inputs':{'source':'__frame__','mask':'m'},'params':{'channel':'alpha'}}],
                  'output':'out'})
            named,other_ms=export(c,out/'named-source-control',T,T+1/FPS)
            named_opaque=[i for i,pixel in enumerate(struct.iter_unpack('<4H',named)) if pixel[3]>65000]
            assert named_opaque==expected,('named graph alpha control failed',len(named_opaque))
        track=c('add_track')['track_id']
        c('add_emitter',track_id=track,start=0,duration=2,config={
            'shape':'layer','emit_clip':clip,'emit_follow':True,'x':.85,'y':.5,
            'rate':55,'life':.8,'life_var':0,'speed':0,'speed_var':0,'gravity':0,'wind':0,
            'drag':0,'turbulence':0,'size0':75,'size1':75,'size_var':0,'color0':[1,1,0],'color1':[1,1,0],
            'alpha0':1,'alpha1':1,'sprite':'hard','seed':71})
        c('save_project',path=str(scene))
        history,history_ms=export(c,out/'range-from-origin',0,T+1/FPS)
    # A fresh server prepares only the late range. Both renders read the
    # exact same saved project and original source file.
    with patch.dict(os.environ,env),Kimo(str(exe),timeout=35) as k:
        c=k.call;c('load_project',path=str(scene))
        isolated,isolated_ms=export(c,out/'isolated-late-frame',T,T+1/FPS)
    a,b=witness(history),witness(isolated)
    diff=sum(x!=y for x,y in zip(struct.iter_unpack('<4H',history),struct.iter_unpack('<4H',isolated)))
    valid=a['particle_pixel_count']>50 and b['particle_pixel_count']>50 and a['left_pixels']>20
    receipt={'schema':1,'binary_sha256':sha(exe),'info':info,'mem_mb':o.mem_mb,
        'source':src,'named_graph':o.named,'project_sha256':sha(scene),'width':W,'height':H,'fps':FPS,'selected_frame':INDEX,
        'source_control':{'sha256':hashlib.sha256(control).hexdigest(),'expected_opaque_pixels':len(expected),
                          'actual_opaque_pixels':len(opaque),'elapsed_ms':ctrl_ms},
        'range_from_origin':dict(a,elapsed_ms=history_ms,frames=INDEX+1),
        'isolated_late':dict(b,elapsed_ms=isolated_ms,frames=1),'valid_history_witness':valid,
        'different_rgba16_pixels':diff,'exact':history==isolated}
    (out/'receipt.json').write_text(json.dumps(receipt,indent=2));print(json.dumps(receipt,indent=2))
    assert valid,receipt
    if o.expected_reference_sha:
        assert a['sha256']==o.expected_reference_sha,('full-range reference drifted',a['sha256'],o.expected_reference_sha)
    if o.expect_clamp:
        assert diff>20 and b['left_pixels']==0 and b['x_min']>a['x_min']+20,'historical clamp not reproduced'
    else:
        assert history==isolated,'late export still disagrees with history-containing reference'
if __name__=='__main__':main()

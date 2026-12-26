"""Actual lossless RGB16+native discrete 5.1 masters, independent frame/sample clocks."""
import copy,hashlib,json,os,shutil,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,pcm,refused,TICK

RATE=48000
FPS=30000/1001
F=12
BASE=1<<23
NAMES=['FL','FR','FC','LFE','SL','SR']


def decode(path,kind):
    args=['ffmpeg','-v','error','-xerror','-i',str(path)]
    if kind=='audio':args+=['-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-']
    else:args+=['-map','0:v:0','-c:v','rawvideo','-pix_fmt','rgb48le','-f','rawvideo','-']
    return subprocess.check_output(args)


def proof(k,d,fault=None):
    c=k.call;c('new_project',width=32,height=32,fps=FPS)
    vt=c('add_track')['track_id']
    for f0,f1,color in [(0,4,[.1345,.745,.2623,1]),(4,8,[.6377,.2314,.8642,1]),(8,12,[.3581,.4797,.1943,1])]:
        c('add_clip',track_id=vt,source_type='solid',start=f0/FPS,duration=(f1-f0)/FPS,color=color)
    f0,f1=1,9;lo,hi=TICK(f0),TICK(f1)
    marks=[(lo-1,0,BASE//8),(lo,1,BASE//4),(hi-1,2,-BASE//8),(hi,3,BASE//4)]
    marks += [(lo+9+j*101,j,(-1)**j*(j+1)*65432) for j in range(6)]
    wav=d/'native.wav';source(wav,6,marks)
    a=c('import_media',path=str(wav))['asset_id'];t=c('add_audio_clip',asset_id=a,start=0,duration=F/FPS)['track_id']
    dst=d/'no-graph.mkv';refused(lambda:c('export_surround_movie',path=str(dst),profile='ffv1_flac_mkv'),'author surround_mix');assert not dst.exists()
    perm=[5,4,2,3,1,0]
    graph={'routes':[{'track_id':t,'source':'native_5_1','map':[NAMES[i] for i in perm]}],
           'master':{'gain':{'db':-6.020599913279624}}}
    c('set_surround_mix',graph=graph);saved=c('get_project')
    reference=pcm(TICK(F),6,[(s,perm[ch],value//2) for s,ch,value in marks])
    audio=d/'reference-master.wav';r=c('export_surround_master',path=str(audio))
    assert r['sample_frames']==TICK(F) and decode(audio,'audio')==reference
    refpic=d/'reference-picture.mkv';c('export_high_bit',path=str(refpic),format='ffv1_16')
    picture=decode(refpic,'video');stride=32*32*6
    assert len(picture)==F*stride
    result={}
    for name,ext,vc,ac,pix in [('ffv1_flac_mkv','mkv','ffv1','flac','gbrp16le'),('png_pcm_mov','mov','png','pcm_s24le','rgb48be')]:
        path=d/('full.'+ext);crop=d/('crop.'+ext)
        p=c('export_surround_movie',path=str(path),profile=name)
        assert p['audio_mix']=='native_surround_graph' and p['verified'] and not p.get('audio_losses')
        assert p['audio_master']['authored_graph'] and p['sample_frames']==TICK(F)
        assert p['verification']['decoded_picture_frames']==F and p['verification']['decoded_audio_sample_frames']==TICK(F)
        assert p['verification']['pcm24_sha256']==hashlib.sha256(reference).hexdigest()
        assert decode(path,'audio')==reference and decode(path,'video')==picture
        meta=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-of','json',str(path)]))['streams']
        assert len(meta)==2;v=next(x for x in meta if x['codec_type']=='video');a=next(x for x in meta if x['codec_type']=='audio')
        assert v['codec_name']==vc and v['pix_fmt']==pix and v['avg_frame_rate']=='30000/1001'
        assert v['color_primaries']=='bt709' and v['color_transfer']=='iec61966-2-1' and v['color_range']=='pc'
        assert a['codec_name']==ac and a['channel_layout']=='5.1(side)' and a['sample_rate']=='48000'
        assert a['channels']==6 and int(a.get('bits_per_raw_sample') or a['bits_per_sample'])==24
        if ext=='mov':assert a['time_base']=='1/48000' and a['duration_ts']==TICK(F)
        q=c('export_surround_movie',path=str(crop),profile=name,start_frame=f0,end_frame=f1)
        assert q['sample_frames']==hi-lo and q['start_sample']==lo and q['verification']['decoded_picture_frames']==f1-f0
        assert decode(crop,'audio')==reference[lo*18:hi*18]
        assert decode(crop,'video')==picture[f0*stride:f1*stride]
        assert q['verification']['pcm24_sha256']==hashlib.sha256(reference[lo*18:hi*18]).hexdigest()
        prior=path.read_bytes();refused(lambda:c('export_surround_movie',path=str(path),profile=name),'exists')
        assert path.read_bytes()==prior
        # Actual native master rejects unclipped overs before publishing
        # any replacement, even when the caller requested overwrite.
        loud=copy.deepcopy(graph);loud['master']['gain']['db']=24
        c('set_surround_mix',graph=loud)
        refused(lambda:c('export_surround_movie',path=str(path),profile=name,overwrite=True),'full scale')
        assert path.read_bytes()==prior
        c('set_surround_mix',graph=graph)
        result[name]={'full_samples':TICK(F),'crop_samples':hi-lo,'start_sample':lo,'layout':a['channel_layout'],
            'picture_identity':True,'pcm24_identity':True,'time_base':a['time_base'],'prior_master_preserved':True}
    # Selected output filename cannot silently choose a different profile.
    wrong=d/'wrong.mkv';refused(lambda:c('export_surround_movie',path=str(wrong),profile='png_pcm_mov'),'requires .mov');assert not wrong.exists()
    if fault is not None:
        # Fault only the independent decoded audio-clock proof, after the
        # real picture, graph audio and MOV candidate have been encoded.
        path=d/'full.mov';prior=path.read_bytes();fault.write_text('bad')
        try:
            refused(lambda:c('export_surround_movie',path=str(path),profile='png_pcm_mov',overwrite=True),'movie decoded 1 PCM sample frames')
        finally:fault.write_text('ok')
        assert path.read_bytes()==prior and not list(d.glob('.kimo-render-*'))
        result['late_audio_clock_failure_keeps_prior_movie']=True
    assert c('get_project')==saved
    print(json.dumps(result))

if __name__=='__main__':
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get('KIMO_BIN',str(root/'target'/'release'/('kimo-mcp.exe' if os.name=='nt' else 'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-surround-movie-') as t:
        d=Path(t);fault=None;env={}
        # All portable picture/PCM/timing/old-file tests run on Windows too.
        # Add a POSIX-only actual late verifier fault injection, no shell
        # prerequisite for the core workflow or its Rust clock tests.
        if os.name=='posix':
            shims=d/'shims';shims.mkdir();shim=shims/'ffprobe';fault=d/'fault';fault.write_text('ok')
            shim.write_text("""#!/bin/sh
for arg do
  case "$arg" in frame=best_effort_timestamp,nb_samples)
    if [ "$(cat "$KIMO_MOVIE_FAULT")" = bad ]; then printf '0,1\n'; exit 0; fi;;
  esac
done
exec "$KIMO_MOVIE_FFPROBE" "$@"
""");shim.chmod(0o755)
            env={'PATH':str(shims)+os.pathsep+os.environ['PATH'],'KIMO_MOVIE_FAULT':str(fault),'KIMO_MOVIE_FFPROBE':shutil.which('ffprobe')}
        from unittest.mock import patch
        with patch.dict(os.environ,env),Kimo(str(exe),timeout=240) as k:proof(k,d,fault)

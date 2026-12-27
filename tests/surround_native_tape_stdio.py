"""Actual opt-in native discrete tape conform: reverse, rate, aliasing, phase and crops."""
import copy,json,math,os,struct,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,pcm,refused
from surround_native_src_stdio import wave
from surround_stems_stdio import unpack
from surround_convolution_stdio import floats
from surround_schema_stdio import strict_valid,tools_schema

RATE=48000
BASE=1<<23

def signal(path,rate,n,freqs):
    raw=bytearray()
    for i in range(n):
        frame=[round(.2*math.sin(math.tau*f*i/rate)*BASE) if f else BASE//32 for f in freqs]
        raw.extend(b''.join(v.to_bytes(3,'little',signed=True) for v in frame))
    wave(path,rate,raw);return bytes(raw)

def audio(path):
    return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-'])

def reverse(raw,stride):return b''.join(raw[i:i+stride] for i in range(len(raw)-stride,-1,-stride))

def proof(k,d):
    c=k.call
    def project(path,start,duration,inp=0,speed=1,tape=True,direction='normal'):
        c('new_project',width=32,height=32,fps=25)
        aid=c('import_media',path=str(path))['asset_id'];clip=c('add_audio_clip',asset_id=aid,start=start,duration=duration,in_point=inp)
        cid=clip['clip_id'];t=clip['track_id']
        if speed!=1:c('set_speed',clip_id=cid,speed=speed)
        if direction!='normal':c('set_time_mode',clip_id=cid,mode=direction)
        route={'track_id':t,'source':'native_5_1'}
        if tape:route['tape_conform']=True
        graph={'routes':[route]}
        result=c('set_surround_mix',graph=graph)['graph'];assert strict_valid({'graph':graph},tools_schema(k,'set_surround_mix')) and strict_valid({'graph':result},tools_schema(k,'set_surround_mix'))
        return cid,graph
    def master(name,**kwargs):
        out=d/(name+'.wav');result=c('export_surround_master',path=str(out),**kwargs);return result,audio(out)
    def tap(name,**kwargs):
        out=d/(name+'.tar');c('export_surround_stems',path=str(out),master_input=True,include_master=False,**kwargs)
        meta,data=unpack(out,d);return meta,data['master-input.wav']
    def report(meta):return meta['native_rate_conform']['tape_conform']['reported_clips'][0]
    # Exact unity forward/reverse. Each speaker has a distinguishable
    # signed marker, including just inside/outside the selected source span.
    path=d/'markers.wav';offset=1440;count=9600;start=1920
    marks=[(offset-1,0,BASE//8),(offset,1,BASE//4),(offset+count-1,2,-BASE//8),(offset+count,3,BASE//4)]
    marks += [(offset+99+ch*700,ch,(-1)**ch*(ch+1)*64201) for ch in range(6)]
    source(path,6,marks);cid,graph=project(path,.04,.2,.03,tape=False)
    a,straight=master('unity-default')
    want=pcm(start+count,6,[(start+s-offset,ch,v) for s,ch,v in marks if offset<=s<offset+count]);assert straight==want
    c('set_time_mode',clip_id=cid,mode='reverse');old=d/'old.wav';old.write_bytes(b'old native master')
    refused(lambda:c('export_surround_master',path=str(old),overwrite=True),'unity-speed');assert old.read_bytes()==b'old native master'
    graph['routes'][0]['tape_conform']=True;c('set_surround_mix',graph=graph)
    meta,rev=master('reverse-unity');expected=pcm(start+count,6,[(start+count-1-(s-offset),ch,v) for s,ch,v in marks if offset<=s<offset+count]);assert rev==expected
    assert report(meta)['direction']=='reverse' and report(meta)['effective_tape_rate']==48000
    cutmeta,cut=master('reverse-unity-crop',start_frame=2,end_frame=5);assert cut==rev[2*1920*18:5*1920*18]
    assert cutmeta['start_sample']==3840
    save=d/'tape.kimo';c('save_project',path=str(save));p=json.loads(save.read_text());assert p['kimo']['schema_version']==16
    p['kimo']['schema_version']=15;bad=d/'old-reader.kimo';bad.write_text(json.dumps(p))
    refused(lambda:c('load_project',path=str(bad)),'schema_version 16')
    c('new_project',width=32,height=32,fps=25);c('load_project',path=str(save));_,reload=master('reverse-reload');assert reload==rev
    c('set_time_mode',clip_id=cid,mode='normal');_,straight_flag=master('unity-flag');assert straight_flag==straight

    # 96 kHz native source physically contains 32 kHz. Slow .5x to 16 kHz.
    # A wrong pre-conversion to 48k would remove that source component.
    path=d/'native96k.wav';raw=signal(path,96000,48000,(32000,8000,17000,0,2000,500))
    cid,graph=project(path,.04,.4,.025,.5)
    sm,slow=master('native96k-slow');wanted=bytes(1920*18)+raw[2400*18:21600*18]
    assert slow==wanted,'slowed native high-band and all channel samples must remain exact'
    r=report(sm);assert (r['source_rate'],r['effective_tape_rate'],r['retimed_source_in_sample'],r['direction'])==(96000,48000,2400,'forward')
    c('set_time_mode',clip_id=cid,mode='reverse');_,slow_rev=master('native96k-slow-reverse')
    assert slow_rev==bytes(1920*18)+reverse(raw[2400*18:21600*18],18)
    _,cut=master('native96k-slow-reverse-crop',start_frame=2,end_frame=8);assert cut==slow_rev[2*1920*18:8*1920*18]

    # Speed 2x, exact input phase and independently measured low-band
    # response plus a 16 kHz original component that would badly alias.
    path=d/'native48k-fast.wav';signal(path,48000,48000,(1000,700,16000,0,400,600))
    cid,graph=project(path,0,.4,.04,2.)
    meta,fast=tap('fast');y=floats(fast);first=960;lo=1000;hi=18000
    err=max(abs(y[i*6]-.2*math.sin(math.tau*2000*(first+i)/48000)) for i in range(lo,hi))
    alias=math.sqrt(sum(y[i*6+2]**2 for i in range(lo,hi))/(hi-lo));db=20*math.log10(max(alias,1e-20)/(.2/math.sqrt(2)))
    assert err<1e-5 and db<-80,(err,db)
    assert (report(meta)['effective_tape_rate'],report(meta)['speed'])==(96000,2.)
    _,fast_crop=tap('fast-crop',start_frame=1,end_frame=7);assert fast_crop==fast[1920*24:7*1920*24]
    c('set_time_mode',clip_id=cid,mode='reverse');_,fast_rev=tap('fast-reverse');assert fast_rev==reverse(fast,24)
    _,rv_crop=tap('fast-reverse-crop',start_frame=1,end_frame=7);assert rv_crop==fast_rev[1920*24:7*1920*24]

    # Unsupported source lattice, fractional timeline edits and freeze must
    # fail without touching a prior master. Old one-shot API never silently
    # accepts the opted-in persisted tape route mode.
    good=d/'prior.wav';c('export_surround_master',path=str(good));prior=good.read_bytes()
    c('set_time_mode',clip_id=cid,mode='freeze',at=0.)
    refused(lambda:c('export_surround_master',path=str(good),overwrite=True),'freeze is not supported');assert good.read_bytes()==prior
    c('set_time_mode',clip_id=cid,mode='normal');c('move_clip',clip_id=cid,start=.5/RATE)
    refused(lambda:c('export_surround_master',path=str(good),overwrite=True),'timeline start');assert good.read_bytes()==prior
    c('move_clip',clip_id=cid,start=0.);c('trim_clip',clip_id=cid,in_point=1/RATE)
    refused(lambda:c('export_surround_master',path=str(good),overwrite=True),'source in-point divided by speed');assert good.read_bytes()==prior
    c('trim_clip',clip_id=cid,in_point=0.);c('set_speed',clip_id=cid,speed=1000/1001)
    refused(lambda:c('export_surround_master',path=str(good),overwrite=True),'effective input rate');assert good.read_bytes()==prior
    unsupported=copy.deepcopy(graph);unsupported['routes'][0]['source']='stereo_mix';snapshot=c('inspect_surround_mix')
    refused(lambda:c('set_surround_mix',graph=unsupported),'only supported on native_5_1');assert c('inspect_surround_mix')==snapshot
    c('set_surround_mix',graph=None);refused(lambda:c('export_surround_master',path=str(good),routes=graph['routes'],overwrite=True),'requires a saved surround graph');assert good.read_bytes()==prior
    # Existing direct picture reverse has a real diagnosed endpoint defect:
    # old actual six-frame picture [5,5,4,3,2,1] vs correct audio [5,4,3,2,1,0].
    # Legacy serialized reverse must still refuse picture-bearing native
    # tape; the new explicit half-open clock is verified on the same source.
    F=6;NF=F*1920;video_wav=d/'av-marker.wav'
    av_marks=[(j*1920+960,ch,(j+1)*BASE//32) for j in range(F) for ch in (0,1)]
    source(video_wav,6,av_marks);rgb=b''.join(bytes([25+j*35,30+j*5,5+j*17])*(32*32) for j in range(F));video=d/'picture-audio.mov'
    subprocess.run(['ffmpeg','-v','error','-f','rawvideo','-pix_fmt','rgb24','-s','32x32','-r','25','-i','-','-i',str(video_wav),'-map','0:v:0','-map','1:a:0','-c:v','png','-pix_fmt','rgb24','-c:a','copy','-t',str(F/25),str(video)],input=rgb,check=True)
    c('new_project',width=32,height=32,fps=25);t=c('add_track')['track_id'];aid=c('import_media',path=str(video))['asset_id'];pic=c('add_clip',track_id=t,source_type='media',asset_id=aid,start=0,duration=F/25)['clip_id']
    c('set_time_mode',clip_id=pic,mode='reverse');c('set_surround_mix',graph={'routes':[{'track_id':t,'source':'native_5_1','tape_conform':True}]})
    oldpcm=d/'prior-av.wav';oldmovie=d/'prior-av.mov';oldpcm.write_bytes(b'prior PCM master');oldmovie.write_bytes(b'prior movie master')
    refused(lambda:c('export_surround_master',path=str(oldpcm),overwrite=True),'verified half-open reverse picture clock')
    refused(lambda:c('export_surround_movie',path=str(oldmovie),profile='png_pcm_mov',overwrite=True),'verified half-open reverse picture clock')
    assert oldpcm.read_bytes()==b'prior PCM master' and oldmovie.read_bytes()==b'prior movie master'
    # Compare reverse against the exact same native forward color pipeline.
    # RGB8 source values are not themselves an RGB48 rendering oracle:
    # existing color conversion can move a displayed RGB8 code by one.
    # Verify every source ordinal independently at RGB8, then demand whole
    # RGB48 frame identity for reverse and crop without rounding away errors.
    def movie_picture(path,pix_fmt):
        return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:v:0','-c:v','rawvideo','-pix_fmt',pix_fmt,'-f','rawvideo','-'])
    assert movie_picture(video,'rgb24')==rgb
    c('set_time_mode',clip_id=pic,mode='normal')
    forward=d/'forward-av.mov'
    c('export_surround_movie',path=str(forward),profile='png_pcm_mov')
    shown=movie_picture(forward,'rgb24')
    assert len(shown)==len(rgb) and max(abs(a-b) for a,b in zip(shown,rgb))<=1
    assert audio(forward)==pcm(NF,6,av_marks)
    stride=32*32*6
    forward48=movie_picture(forward,'rgb48le')
    assert len(forward48)==F*stride
    c('set_time_mode',clip_id=pic,mode='reverse',picture_clock='half_open')
    fixed=d/'fixed-av.mov'
    c('export_surround_movie',path=str(fixed),profile='png_pcm_mov')
    got=movie_picture(fixed,'rgb48le')
    assert got==reverse(forward48,stride), 'half-open reverse picture must read 5,4,3,2,1,0 exactly once'
    assert audio(fixed)==pcm(NF,6,[(NF-1-i,ch,val) for i,ch,val in av_marks])
    crop=d/'fixed-av-crop.mov'
    c('export_surround_movie',path=str(crop),profile='png_pcm_mov',start_frame=1,end_frame=5)
    got_crop=movie_picture(crop,'rgb48le')
    assert got_crop==got[stride:5*stride]
    assert audio(crop)==audio(fixed)[1920*18:5*1920*18]
    saved=d/'half-open-reverse.kimo';c('save_project',path=str(saved))
    assert json.loads(saved.read_text())['kimo']['schema_version']==17
    c('load_project',path=str(saved))
    _,linked_rev=master('half-open-reloaded')
    assert linked_rev==audio(fixed)
    # The identical source file remains legal when explicitly used as audio
    # only; this no longer implies that its reversed picture is synchronized.
    project(video,0,F/25,0,1,True,'reverse');_,aud_only=master('reverse-explicit-audio-only-movie')
    assert aud_only==pcm(NF,6,[(NF-1-i,ch,val) for i,ch,val in av_marks])
    print(json.dumps({'exact_unity_reverse_and_crop_reload':True,'unity_forward_legacy_unchanged':True,
        'direct_picture_bearing_reverse_refused_before_master_or_movie_replacement':True,'explicit_audio_only_reverse_native_movie_source_exact':True,'explicit_half_open_reverse_native_av_and_crop_exact':True,
        'native96k_slow_direct_preserves_32khz_source_samples':True,'fast_low_band_max_abs_error':err,
        'fast_alias_rejection_db':db,'exact_fast_forward_reverse_crop_float32_identity':True,
        'unsupported_clock_keeps_prior_master':True,'minimum_schema':16,'exact_picture_minimum_schema':17}))

if __name__=='__main__':
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get('KIMO_BIN',str(root/'target'/'release'/('kimo-mcp.exe' if os.name=='nt' else 'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-native-tape-') as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

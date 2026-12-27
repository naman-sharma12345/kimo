"""Exact original-media pins for direct sound reads, authored edits, and memo hits.
Actual native MCP, independently generated nonmusical PCM, no external source or models.
"""
import array,json,math,os,sys,tempfile,wave
from pathlib import Path
from surround_master_stdio import Kimo,refused

RATE=48000
N=RATE*12


def write_source(path, scale):
    # Repeat a decaying machine actuator impulse. Generated test signal,
    # not music, a tune, or a recording. Different amplitudes share timing.
    data=array.array('h')
    for i in range(N):
        j=(i+RATE//8)%(RATE//2)
        if j<2400:
            x=(.7*math.exp(-j/250.)*math.sin(j*.21)+.3*math.exp(-j/500.)*((((j*30989+3113)&65535)/32768.)-1.))
        else:x=.02*math.sin(i*.021)
        v=round(30000*scale*x)
        data.extend([v,v])
    if sys.byteorder!='little':data.byteswap()
    with wave.open(str(path),'wb') as w:
        w.setnchannels(2);w.setsampwidth(2);w.setframerate(RATE);w.writeframes(data.tobytes())


def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25)
    p=d/'machine.wav';write_source(p,.8);old=p.read_bytes();st=p.stat()
    decoy=d/'decoy.wav';write_source(decoy,.23)
    assert len(old)==decoy.stat().st_size and old!=decoy.read_bytes()
    a=c('import_media',path=str(p))['asset_id']
    ar=c('add_audio_clip',asset_id=a,start=0,duration=12)
    cid,tid=ar['clip_id'],ar['track_id']
    # Separate valid unpinned source on another track for negative scope
    # control. A changed pin must never block unrelated selected assets.
    b=c('import_media',path=str(decoy))['asset_id']
    other=c('add_audio_clip',asset_id=b,start=0,duration=.8)
    t=c('add_track')['track_id']
    pic=c('add_clip',track_id=t,source_type='solid',start=0,duration=12,color=[.25,.25,.25,1])['clip_id']
    c('pin_original_media',asset_ids=[a])
    keyargs={'clip_id':pic,'source_clip_id':cid,'property':'opacity','min':0.,'max':1.,'response':'linear','ceiling_db':.5,'window':.02}
    oldpeak=c('audio_probe',target={'clip_id':cid},end=.8)['loudness']['sample_peak_dbfs']
    assert c('audio_to_keyframes',**keyargs)['keys']>0
    c('undo')
    speech_targets=[{'clip_id':cid},{'track_id':tid},'mix']
    # Populate the PCM memo with exact same target/project keys that are
    # called after the replacement. Each future hit must re-verify a pin.
    for target in speech_targets:c('audio_speech_intervals',target=target,mode='silence',end=.8)
    before=c('get_project')
    p.write_bytes(decoy.read_bytes());os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    assert p.stat().st_size==st.st_size and p.stat().st_mtime_ns==st.st_mtime_ns
    sentinel=b'existing derived file must not be overwritten'
    target=d/'machine_remix_8s.wav';target.write_bytes(sentinel)
    checks=[('audio_probe',{'target':{'clip_id':cid},'end':.8}),
        ('measure_loudness',{'clip_id':cid}),('normalize_loudness',{'clip_id':cid}),
        ('audio_spectrum',{'clip_id':cid,'fft_size':1024,'end':.8,'spectrum_points':0}),
        ('read_samples',{'target':'clip:'+cid,'start':.36,'end':.38,'format':'json'}),
        ('audio_transients',{'target':{'clip_id':cid},'end':1.,'max_items':16}),
        ('track_beats',{'asset_id':a,'duration':12}),('music_structure',{'asset_id':a,'duration':12}),
        ('find_assets',{'name_glob':'machine.wav','probe_audio':True}),
        ('audio_to_keyframes',keyargs),('remix_music',{'clip_id':cid,'duration':8.}),
        ('beat_cut',{'clip_ids':[pic],'audio_clip_id':cid}),
        ('auto_rough_cut',{'asset_ids':[a]}),('finish_audio',{}),
        ('cut_to_beat',{'music_asset_id':a,'asset_ids':[b]}),
        ('cut_to_speech',{'dialogue_asset_id':a,'asset_ids':[b]}),
        # A changed pin must fail BEFORE recognizing speech (no model or
        # recognizer fetch). The launch sets missing executable/model
        # environment paths so a regressed source gate cannot call ASR.
        ('auto_captions',{'clip_ids':[cid]})]
    for dest in speech_targets:
        checks.append(('audio_speech_intervals',{'target':dest,'mode':'silence','end':.8}))
    for name,args in checks:
        refused(lambda:c(name,**args),'content identity mismatch')
        assert c('get_project')==before,name
        assert target.read_bytes()==sentinel,name
    refused(lambda:c('export_audio',path=str(d/'strict.wav')),'content identity mismatch')
    assert not (d/'strict.wav').exists()
    assert c('find_assets',name_glob='machine.wav')['count']==1 # stored metadata only
    assert c('find_assets',name_glob='decoy.wav',probe_audio=True)['matches'][0]['has_audio']
    other_peak=c('audio_probe',target={'clip_id':other['clip_id']},end=.8)['loudness']['sample_peak_dbfs']
    assert other_peak<oldpeak-5
    c('audio_speech_intervals',target={'track_id':other['track_id']},mode='silence',end=.8)
    # Explicit caller path (not a project asset ID) intentionally reads the
    # specified file, even when it also happens to be the changed original.
    raw=c('read_samples',target='file:'+str(p),start=.36,end=.38,format='json')
    c('unpin_original_media',asset_ids=[a])
    again=c('read_samples',target='clip:'+cid,start=.36,end=.38,format='json')
    assert raw['hash']==again['hash']
    assert c('audio_probe',target={'clip_id':cid},end=.8)['loudness']['sample_peak_dbfs']<oldpeak-5
    print(json.dumps({'direct_and_cached_PIN_refusals':len(checks),'unchanged_project_and_existing_derived_file':True,
        'unrelated_asset_and_track_still_readable':True,'literal_path_and_explicit_unpin_unchanged':True}))

if __name__=='__main__':
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get('KIMO_BIN',str(root/'target'/'release'/('kimo-mcp.exe' if os.name=='nt' else 'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-direct-pin-') as t:
        from unittest.mock import patch
        env={'KIMO_WHISPER_BIN':str(Path(t)/'missing-asr'),'KIMO_WHISPER_MODEL':str(Path(t)/'missing-model')}
        with patch.dict(os.environ,env),Kimo(str(exe),timeout=150) as k:proof(k,Path(t))

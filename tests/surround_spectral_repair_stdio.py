"""Actual editable absolute-clock spectral brush, native source snapshots and
whole FLOAT32 PCM. Original nonmusical engineering sweeps and diagnostic
partial tones only; no recovered/source-separation identity claim.
"""
import array
import copy
import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import select
import struct
import subprocess
import tempfile
import threading

from surround_master_stdio import Kimo, KimoError, ROOT, refused
from surround_native_src_stdio import wave
from surround_float_master_stdio import read
from surround_stems_stdio import unpack

SR=48000
FPS=25
N=96000
PREFIX=512
BASE=8388608
REFERENCE=2250000017
MASK_SIZE=2048
HOP=MASK_SIZE//4

def sha(b):return hashlib.sha256(b).hexdigest()

def raise_cos(x):return 0. if x<=0 else 1. if x>=1 else .5-.5*math.cos(math.pi*x)

def sweepfreq(i):return 3500+.055*(i-24000)

def stroke(a,b,f,half,db):
    return dict(keys=[dict(sample=i,low_hz=f(i)-half,high_hz=f(i)+half)for i in (a,b)],
                time_feather_samples=2048,frequency_feather_hz=128.,attenuation_db=db)

def repair():
    return dict(kind='spectral_repair',fft_size=MASK_SIZE,linked_speakers=['FL','FR'],strokes=[
        stroke(22976,63024,sweepfreq,230,46),
        stroke(39200,48400,sweepfreq,200,56),
        stroke(68800,80200,lambda i:2520.,150,48)])

def stencil_wave(path,channels,raw,rate=SR,rf64=False):
    guid=bytes.fromhex('0100000000001000800000aa00389b71')
    fmt=struct.pack('<HHIIHHHHI16s',0xfffe,channels,rate,rate*channels*3,channels*3,24,22,24,0x60f if channels==6 else 3,guid)
    body=b'fmt '+struct.pack('<I',40)+fmt+b'data'+struct.pack('<I',0xffffffff if rf64 else len(raw))+raw
    if rf64:
        ds=struct.pack('<QQQI',4+36+len(body),len(raw),len(raw)//(channels*3),0)
        path.write_bytes(b'RF64'+struct.pack('<I',0xffffffff)+b'WAVEds64'+struct.pack('<I',28)+ds+body)
    else:path.write_bytes(b'RIFF'+struct.pack('<I',4+len(body))+b'WAVE'+body)

def fixture(d):
    # Uncorrupted protected diagnostic lower-band signal; two temporally
    # local original engineering interference signals, one moving in Hz.
    native=[];clean=[];source=bytearray();second=bytearray((-BASE//3).to_bytes(3,"little",signed=True)+(BASE//3).to_bytes(3,"little",signed=True));expected=bytearray()
    for i in range(-PREFIX,N+16):
        if i<0 or i>=N:
            vals=[BASE//8,0,0,0,0,0];source.extend(b''.join(v.to_bytes(3,'little',signed=True)for v in vals));continue
        theta=math.tau*i/SR
        v=.085*math.sin(380*theta)+.047*math.cos(960*theta+.2)+.018*math.sin(1410*theta+.6)
        env=raise_cos((i-24000)/2048)*raise_cos((62000-i)/2048)
        t=i-24000
        chirp=.20*env*math.sin(math.tau*(3500*t+.5*.055*t*t)/SR+.3)
        env2=raise_cos((i-70000)/1024)*raise_cos((79000-i)/1024)
        hum=.16*env2*math.sin(2520*theta+.2)
        a=2*round((v+chirp+hum)*BASE/2);q=2*round(v*BASE/2)
        # FL/FR form an exact scaled pair. Unselected FC contains the
        # same moving interference, and must remain untouched.
        vals=[a,-a//2,a//4,BASE//16,BASE//8,-BASE//16]
        native.append(vals);clean.append(q/BASE)
        source.extend(b''.join(j.to_bytes(3,'little',signed=True)for j in vals))
        z=BASE//8 if i in (13000,93000)else 0
        second.extend(b''.join(j.to_bytes(3,'little',signed=True)for j in (0,z)))
        expected.extend(struct.pack('<6f',*(j/BASE for j in vals[:5]),(vals[5]+z)/BASE))
    src=d/'moving-interference-native.wav';stencil_wave(src,6,source,rf64=True)
    stereo=d/'direct-stereo-pinned.wav';stencil_wave(stereo,2,second)
    (d/'withheld-clean-fl.f32le').write_bytes(b''.join(struct.pack('<f',v)for v in clean))
    return src,stereo,bytes(expected),clean

def active_support(config):
    n=config['fft_size'];hop=n//4;out=[];active=0
    for start in range(-(n-hop),N,hop):
        center=start+n//2
        if not any(s['attenuation_db']>0 and s['keys'][0]['sample']-s['time_feather_samples']<center<s['keys'][-1]['sample']+s['time_feather_samples']for s in config['strokes']):
            continue
        active+=1;a,b=max(0,start),min(N,start+n)
        if a<b:
            if out and a<=out[-1][1]:out[-1]=(out[-1][0],max(out[-1][1],b))
            else:out.append((a,b))
    return active,out

def oracle(dry,config):
    """Independent explicit zero-padded, complex two-sided SciPy FFT
    and complete program overlap normalization. No native RustFFT code."""
    import numpy as np
    from scipy import fft
    x=np.frombuffer(dry,dtype='<f4').astype(np.float64).reshape(N,6)
    n=config['fft_size'];hop=n//4
    w=np.sqrt(np.maximum(0,.5-.5*np.cos(2*np.pi*np.arange(n)/n)))
    hz=np.abs(fft.fftfreq(n,1/SR));norm=np.zeros(N);res=np.zeros_like(x)
    picked=[['FL','FR','FC','LFE','SL','SR'].index(s)for s in config['linked_speakers']]
    for start in range(-(n-hop),N,hop):
        center=start+n//2;a,b=max(0,start),min(N,start+n)
        at=a-start;stop=b-start
        norm[a:b]+=w[at:stop]**2
        db=np.zeros(n)
        for s in config['strokes']:
            keys=s['keys'];ts=[v['sample']for v in keys];t=s['time_feather_samples']
            weight=raise_cos((center-ts[0]+t)/t)*raise_cos((ts[-1]+t-center)/t)
            if weight==0 or s['attenuation_db']==0:continue
            lo,hi=(np.interp(center,ts,[v[k]for v in keys])for k in ('low_hz','high_hz'))
            width=s['frequency_feather_hz']
            edge=np.minimum(np.clip((hz-lo+width)/width,0,1),np.clip((hi+width-hz)/width,0,1))
            z=.5-.5*np.cos(np.pi*edge)
            db=np.maximum(db,z*weight*s['attenuation_db'])
        if not np.any(db):continue
        block=np.zeros((n,len(picked)));block[at:stop,:]=x[a:b,picked]
        spec=fft.fft(block*w[:,None],axis=0)
        delta=fft.ifft(spec*np.expm1(-db*np.log(10)/20)[:,None],axis=0).real*w[:,None]
        res[a:b,picked]+=delta[at:stop,:]
    assert np.max(abs(norm-2))<2e-15
    result=(x+res/norm[:,None]).astype('<f4')
    # Preserve the exact dry word when the residual is zero.
    y=np.frombuffer(dry,dtype='<f4').reshape(N,6)
    result[res==0]=y[res==0]
    return result

def asfloats(b):
    a=array.array('f');a.frombytes(b)
    if os.sys.byteorder!='little':a.byteswap()
    return a

def quant(v):
    z=v*BASE
    return min(8388607,max(-8388608,math.floor(z+.5)if z>=0 else math.ceil(z-.5)))

def measured(dry,wet,clean,config,external):
    x,y=asfloats(dry),asfloats(wet);assert len(x)==len(y)==N*6
    active,intervals=active_support(config)
    unchanged=selected_outside=changed=0;max_phase=0.
    for i in range(N):
        inside=any(a<=i<b for a,b in intervals)
        for ch in range(6):
            j=i*6+ch
            if ch>=2 or not inside:
                assert dry[4*j:4*j+4]==wet[4*j:4*j+4],(i,ch)
                unchanged+=1
                if ch<2:selected_outside+=1
            else:changed+=int(dry[4*j:4*j+4]!=wet[4*j:4*j+4])
        max_phase=max(max_phase,abs(y[i*6+1]+.5*y[i*6]))
    assert changed and max_phase==0.
    e0=math.fsum((x[6*i]-clean[i])**2 for i in range(N))
    e1=math.fsum((y[6*i]-clean[i])**2 for i in range(N))
    recovery=10*math.log10(e0/e1)
    def band(start,end,f,series):
        a=math.fsum(series[i]*math.cos(math.tau*f*i/SR)for i in range(start,end))
        b=math.fsum(series[i]*math.sin(math.tau*f*i/SR)for i in range(start,end))
        return math.hypot(a,b)
    wet_fl=y[::6]
    protected=max(abs(20*math.log10(band(26000,60000,f,wet_fl)/band(26000,60000,f,clean)))for f in (380,960,1410))
    # Actual withheld full-sample error includes all transition samples.
    assert recovery>30. and protected<.01,(recovery,protected)
    err=0.;equal=0
    if external:
        import numpy as np
        z=oracle(dry,config);actual=np.frombuffer(wet,dtype='<f4').reshape(N,6)
        err=float(np.max(np.abs(z.astype(np.float64)-actual.astype(np.float64))))
        equal=int(np.count_nonzero(z.view('<u4')==actual.view('<u4')))
        assert err<2.5e-7,err
    return dict(verified_full_pcm_bytes=len(wet),unchanged_words=unchanged,selected_outside_words=selected_outside,
                changed_inside_words=changed,exact_linked_half_phase_max_error=max_phase,heldout_sdr_gain_db=recovery,
                protected_band_max_error_db=protected,independent_max_linear_error=err,independent_exact_words=equal,
                active_windows=active,active_support=intervals,active_support_samples=sum(b-a for a,b in intervals))

def late_race(c,d,source,competing):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    raw=source.read_bytes();st=source.stat();target=d/('competing.wav'if competing else'late.wav')
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d if competing else source),0x100 if competing else 0x10)>=0
        fired=threading.Event()
        def mutate():
            if not select.select([fd],[],[],30)[0]:return
            events=os.read(fd,4096)
            if competing:
                if b'.kimo-render-'not in events:return
                target.write_bytes(b'previous output')
            else:
                data=bytearray(raw);data[-1]^=1
                source.write_bytes(data);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
            fired.set()
        t=threading.Thread(target=mutate,daemon=True);t.start();err=None
        try:c('export_surround_float_master',path=str(target))
        except KimoError as e:err=str(e)
        t.join(31);assert fired.is_set() and err,err
        if competing:
            assert 'exist'in err.lower()or'publish'in err.lower(),err
            assert target.read_bytes()==b'previous output'
        else:assert 'spectral repair reviewed live source changed'in err and not target.exists(),err
        assert not list(d.glob('.kimo-render-*'))
        return True
    finally:
        os.close(fd)
        if not competing:source.write_bytes(raw);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))

def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=FPS)
    src,stereo,expected,clean=fixture(d);original=src.read_bytes();other=stereo.read_bytes()
    a=c('import_media',path=str(src))['asset_id'];t=c('add_audio_clip',asset_id=a,start=0,in_point=PREFIX/SR,duration=2)['track_id']
    b=c('import_media',path=str(stereo))['asset_id'];u=c('add_audio_clip',asset_id=b,start=0,in_point=1/SR,duration=2)['track_id']
    config=repair();base=dict(routes=[dict(track_id=t,source='native_5_1'),dict(track_id=u,source='stereo_mix',map=[None,'SR'])])
    route=copy.deepcopy(base);route['routes'][0]['stage']=dict(inserts=[config])
    before=c('get_project');refused(lambda:c('set_surround_mix',graph=route),'fully pinned')
    assert c('get_project')==before;refusals=1
    c('pin_original_media',asset_ids=[a,b])
    def setgraph(g):c('set_surround_mix',graph=g);return c('inspect_surround_mix')
    def render(name,**kw):
        p=d/(name+'.wav');state=c('get_project')
        r=c('export_surround_float_master',path=str(p),timeline_origin_samples=str(REFERENCE),**kw)
        data,ref=read(p);assert r['pcm_f32le_sha256']==sha(data) and ref==REFERENCE+r['start_sample']
        assert r['sample_frames']*24==len(data)
        s=r['spectral_repair'];assert s['private_exact_source_copies_verified'] and s['live_source_pins_reverified'] and s['full_programme_absolute_record_clock']
        pins={v['asset_id']:v for v in s['source_pins']};assert set(pins)=={a,b}
        assert pins[a]['sha256']==sha(original) and pins[a]['channels']==6 and pins[a]['container']=='RF64'
        assert pins[b]['sha256']==sha(other) and pins[b]['channels']==2
        assert c('get_project')==state
        return p,r,data
    disabled=copy.deepcopy(route)
    for s in disabled['routes'][0]['stage']['inserts'][0]['strokes']:s['attenuation_db']=0.
    setgraph(disabled);_,zr,dry=render('dry')
    assert dry==expected,'actual dry direct pinned PCM differs from independent source combination'
    assert zr['spectral_repair']['authored_support'][0]['active_windows']==0
    snapshot=setgraph(route);full,meta,wet=render('route-repaired')
    external=os.environ.get('KIMO_VERIFY_SPECTRAL_REFERENCE')=='1'
    metrics=measured(dry,wet,clean,config,external)
    audit=meta['spectral_repair']['authored_support'][0]
    assert audit['stage_kind']=='route' and audit['stage_id']==t and audit['active_windows']==metrics['active_windows']
    assert audit['active_support']==[dict(start_sample=a,end_sample_exclusive=b)for a,b in metrics['active_support']]
    _,_,crop=render('crop',start_frame=7,end_frame=43)
    assert crop==wet[7*1920*24:43*1920*24]
    # Immutable graph edit absolute record coordinates; overlap order
    # independence and undo/redo through the actual saved graph.
    reverse=copy.deepcopy(route);reverse['routes'][0]['stage']['inserts'][0]['strokes'].reverse()
    reversed_snapshot=setgraph(reverse);_,_,data=render('reversed-strokes');assert data==wet
    diff=c('project_diff',a='undo:1',b='current');assert diff['identical'] is False and diff['audio_graph_changes']['spectral_repair'] is True
    state=c('get_project');refused(lambda:c('project_merge',base='undo:1',theirs='current',dry_run=True),'differing spectral repair graph state');refusals+=1;assert c('get_project')==state
    c('undo');assert c('inspect_surround_mix')==snapshot
    c('redo');assert c('inspect_surround_mix')==reversed_snapshot
    c('undo');assert c('inspect_surround_mix')==snapshot
    # Actual same buffer in a named submix and at the final master.
    sub=copy.deepcopy(base);sub['routes'][0]['bus']='restoration';sub['buses']=[dict(id='restoration',stage=dict(inserts=[config]))]
    setgraph(sub);_,_,data=render('submix-repaired');assert data==wet
    tar=d/'submix.tar';r=c('export_surround_stems',path=str(tar),buses=['restoration'],master_input=True,include_master=False)
    assert r['spectral_repair']['private_exact_source_copies_verified']
    _,stem=unpack(tar,d);assert stem['master-input.wav']==wet
    master=copy.deepcopy(base);master['master']=dict(inserts=[config])
    setgraph(master);_,_,data=render('master-repaired');assert data==wet
    pcm=d/'native-delivery.wav';r=c('export_surround_master',path=str(pcm))
    dec=subprocess.check_output(['ffmpeg','-v','error','-i',str(pcm),'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-'])
    expected_pcm=b''.join(quant(v[0]).to_bytes(3,'little',signed=True)for v in struct.iter_unpack('<f',wet))
    assert dec==expected_pcm and r['spectral_repair']['live_source_pins_reverified']
    snapshot=setgraph(route);project=d/'spectral-repair.kimo';c('save_project',path=str(project))
    saved=json.loads(project.read_text());assert saved['kimo']['schema_version']==35
    saved['kimo']['schema_version']=34;old=d/'under-declared.kimo';old.write_text(json.dumps(saved))
    refused(lambda:c('load_project',path=str(old)),'schema_version');refusals+=1
    assert c('inspect_surround_mix')==snapshot
    c('new_project',width=64,height=64,fps=FPS);c('load_project',path=str(project));assert c('inspect_surround_mix')==snapshot
    _,_,data=render('reloaded');assert data==wet
    no=d/'never.wav'
    def reject_graph(change,phrase):
        nonlocal refusals
        g=copy.deepcopy(route);change(g['routes'][0]['stage']['inserts'][0])
        state=c('get_project');refused(lambda:c('set_surround_mix',graph=g),phrase);assert c('get_project')==state;refusals+=1
    reject_graph(lambda p:p.update(fft_size=1000),'fft_size')
    reject_graph(lambda p:p.update(linked_speakers=['FL','FL']),'unique linked speakers')
    reject_graph(lambda p:p['strokes'][0]['keys'].reverse(),'strictly increasing')
    reject_graph(lambda p:p['strokes'][0].update(time_feather_samples=1),'time feather')
    reject_graph(lambda p:p['strokes'][0]['keys'][0].update(low_hz=3499,high_hz=3500),'one FFT bin')
    reject_graph(lambda p:p['strokes'][-1]['keys'][-1].update(sample=N+1),'beyond full programme')
    refused(lambda:c('export_surround_float_master',path=str(no),allow_unrouted=True),'complete routed source');refusals+=1
    refused(lambda:c('export_surround_master',path=str(no),overwrite=True),'create-only');refusals+=1
    for channels in (2,6):
        refused(lambda:c('export_audio_as',path=str(no),channels=channels),'spectral repair');refusals+=1
    assert not no.exists()
    # Live original bytes are not read to generate PCM after staging; a
    # same-stat mutation before or after the exact copy is refused.
    st=src.stat();bad=bytearray(original);bad[-1]^=1;src.write_bytes(bad);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:refused(lambda:c('export_surround_float_master',path=str(no)),'full SHA256');refusals+=1
    finally:src.write_bytes(original);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    late=comp=False
    if os.environ.get('KIMO_VERIFY_SPECTRAL_RACE')=='1':
        late=late_race(c,d,src,False);refusals+=1;comp=late_race(c,d,src,True);refusals+=1
    assert src.read_bytes()==original and stereo.read_bytes()==other and not no.exists()
    # Actual independent wrong native clock, not a metadata-only failure.
    c('new_project',width=64,height=64,fps=FPS)
    wrong=d/'wrong-96000.wav';wave(wrong,96000,bytes(2*96000*18))
    aa=c('import_media',path=str(wrong))['asset_id'];tt=c('add_audio_clip',asset_id=aa,start=0,duration=2)['track_id']
    c('pin_original_media',asset_ids=[aa])
    g=dict(routes=[dict(track_id=tt,source='native_5_1',stage=dict(inserts=[config]))])
    setgraph(g);refused(lambda:c('export_surround_float_master',path=str(no)),'actual native 48k');refusals+=1
    assert not no.exists() and not list(d.glob('.kimo-render-*'))
    # Real tiny direct PCM sources, known one sample shorter than the
    # explicitly authored window (both ingress profiles), not metadata
    # estimated from player duration. Admission must fail before mixing.
    short_brush=dict(kind='spectral_repair',fft_size=1024,linked_speakers=['FL'],strokes=[
        dict(keys=[dict(sample=256,low_hz=400,high_hz=800),dict(sample=1024,low_hz=500,high_hz=1000)],
             time_feather_samples=512,frequency_feather_hz=96,attenuation_db=20)])
    for channels,route_kind in ((2,'stereo_mix'),(6,'native_5_1')):
        c('new_project',width=64,height=64,fps=FPS)
        tiny=d/f'tiny-{channels}.wav';stencil_wave(tiny,channels,bytes(1919*channels*3))
        a0=c('import_media',path=str(tiny))['asset_id'];clip=c('add_audio_clip',asset_id=a0,start=0,duration=1920/SR)
        c('pin_original_media',asset_ids=[a0])
        g=dict(routes=[dict(track_id=clip['track_id'],source=route_kind,stage=dict(inserts=[short_brush]))])
        setgraph(g);state=c('get_project')
        refused(lambda:c('export_surround_float_master',path=str(no)),'exceeds actual pinned PCM');refusals+=1
        assert c('get_project')==state and not no.exists()
    # Same real pinned stereo, exact record span, fractional source-in is
    # not rounded by the legacy route. Then independently fractional
    # record and legacy built-in DSP refusals on an adequate direct file.
    c('new_project',width=64,height=64,fps=FPS)
    adequate=d/'adequate-stereo.wav';stencil_wave(adequate,2,bytes(4096*2*3))
    aa=c('import_media',path=str(adequate))['asset_id'];c('pin_original_media',asset_ids=[aa])
    cp=c('add_audio_clip',asset_id=aa,start=0,in_point=.5/SR,duration=1920/SR)
    g=dict(routes=[dict(track_id=cp['track_id'],source='stereo_mix',stage=dict(inserts=[short_brush]))])
    state=c('get_project');refused(lambda:c('set_surround_mix',graph=g),'exact 48k source and record sample lattice');refusals+=1;assert c('get_project')==state
    c('trim_clip',clip_id=cp['clip_id'],in_point=0)
    c('move_clip',clip_id=cp['clip_id'],start=.5/SR)
    state=c('get_project');refused(lambda:c('set_surround_mix',graph=g),'exact 48k source and record sample lattice');refusals+=1;assert c('get_project')==state
    c('move_clip',clip_id=cp['clip_id'],start=0)
    c('set_audio',clip_id=cp['clip_id'],highpass=300)
    state=c('get_project');refused(lambda:c('set_surround_mix',graph=g),'nondefault legacy clip DSP');refusals+=1;assert c('get_project')==state
    c('set_audio',clip_id=cp['clip_id'],highpass=0)
    setgraph(g);state=c('get_project')
    refused(lambda:c('set_audio',clip_id=cp['clip_id'],pitch=2),'nondefault legacy clip DSP');refusals+=1
    assert c('get_project')==state and not no.exists()
    metrics.update(refusals=refusals,exact_crop_reload_undo_stroke_order_and_stages=True,exact_stem_master_input=True,
                   exact_pcm24_delivery_bytes=len(dec),private_source_count=2,independent_scipy_oracle=external,
                   late_source_rehash_race=late,competing_destination_preserved=comp,technical_fixture=True,
                   restored_payload_sha256=sha(wet))
    print(json.dumps(metrics));return metrics

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-spectral-repair-')as td,Kimo(str(exe),timeout=300)as k:proof(k,Path(td))

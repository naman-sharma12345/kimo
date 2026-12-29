"""Measured native causal room-response acquisition, full independent ridge
and actual convolution print. Original nonmusical diagnostic excitation;
optional licensed measured RIR used only as explicitly simulated capture.
"""
import copy
import ctypes
import json
import math
import os
from pathlib import Path
import random
import select
import struct
import subprocess
import tempfile
import threading
import zipfile

from production_bwf_stdio import Kimo, ROOT, refused, wave, track_xml, sha, decode
from surround_master_stdio import source
from mcp_client import KimoError

TOOL='measure_verified_native_room_response'
SCALE=8388608
RATE=48000
GUARD=256
REF=621000023
MIC_REF={'interleave_index':3,'recorder_channel_index':9}
MICS=[{'interleave_index':1,'recorder_channel_index':2},{'interleave_index':4,'recorder_channel_index':6}]
ARCHIVE_SHA='68b371e2ae702bec35ada7c3c80fff8ebfe4d1ac46cc2e5d532f1818f29ed366'
MEMBER='C024-01-W.flac'
MEMBER_SHA='9e973796f97206e6fca76e710471823dc1b3920a31dc1bdf8614a36754d8d3fb'
ARCHIVE_URL='https://last.hit.bme.hu/sites/default/files/documents/C024%20-%20studio.zip'

def fwords(a):return b''.join(struct.pack('<f',v)for v in a)
def f32(v):return struct.unpack('<f',struct.pack('<f',v))[0]
def dot(a,b):return math.fsum(x*y for x,y in zip(a,b))
def norm(a):return math.sqrt(dot(a,a))
def q24(v):
    w=round(v*SCALE);assert -SCALE<w<SCALE-1,w
    return w

def pcm_words(a):return b''.join(int(v).to_bytes(3,'little',signed=True)for v in a)
def ff(path):return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_f32le','-f','f32le','-'])

def direct_conv(a,h,n):
    out=[0.]*n
    for i,x in enumerate(a):
        if x:
            for j,k in enumerate(h[:n-i]):out[i+j]+=x*k
    return out

def small_ir():
    rng=random.Random(50091);h=[]
    for m in range(2):
        x=[0.]*128
        for i in range(9+m,128):x[i]=rng.uniform(-.025,.025)*math.exp(-(i-9)/45.)
        for i,v in [(9+m,.48), (25-m,-.13), (61+m,.09), (127,.003)]:x[i]+=v*(-1 if m else 1)
        h.append(x)
    return h

def design(L,E):
    frame=GUARD+E+L-1+GUARD
    starts=[L+73+i*(frame+L+97) for i in range(3)]
    return frame,starts

def author(d,ir,excitation,variant='normal',rf64=True,large=False):
    L=len(ir[0]);E=excitation;N,starts=design(L,E);total=starts[-1]+N+7
    source_words=[0]*(total*4);caps=[]
    for j,start in enumerate(starts):
        rng=random.Random(7729+(0 if variant=='duplicate'else j)*2029)
        if variant=='weak':a=[0]*E
        elif variant=='narrow':a=[q24(.10*math.sin(math.tau*i/(64.+j*7))) for i in range(E)]
        else:a=[q24(rng.uniform(-.12,.12) if not large else rng.uniform(-.07,.07))for _ in range(E)]
        ref=[0]*GUARD+a+[0]*(L-1+GUARD);x=[v/SCALE for v in ref]
        resp=[]
        for m,h in enumerate(ir):
            hh=[v*1.35 for v in h] if variant=='varying' and j==2 else h
            if large:
                import numpy as np
                from scipy.signal import fftconvolve
                y=fftconvolve(np.array(x),np.array(hh),mode='full')[:N]
                # Mathematically exact zero guards: remove only FFT numeric
                # residue far below half one actual quantization word.
                y=np.rint(y*SCALE).astype(np.int32).tolist();assert min(y)>-SCALE and max(y)<SCALE-1
            else:y=[q24(v) for v in direct_conv(x,hh,N)]
            if variant=='silent_response':y=[0]*N
            if variant=='tail' and j==2:y[-30]=q24(.4)
            if variant=='clip' and j==0:y[GUARD+10]=SCALE-1
            resp.append(y)
        for i in range(N):
            p=4*(start+i);source_words[p+2]=ref[i]
            source_words[p]=resp[0][i]
            if len(resp)>1:source_words[p+3]=resp[1][i]
            source_words[p+1]=(i%23)-11 # unrelated unselected column
        if variant=='guard' and j==0:source_words[4*(start-1)+2]=1
        if variant=='decay' and j==1:source_words[4*(start+N-1)+2]=1
        caps.append((x,[[w/SCALE for w in y]for y in resp]))
    if variant=='short':source_words=source_words[:4*(starts[-1]+N-1)]
    raw=pcm_words(source_words);s=d/(variant+'-capture.wav');rate=96000 if variant=='rate'else RATE
    xml=track_xml(REF,rate=rate).replace('Boom α'.encode(),b'Electrical excitation').replace(b'Mix L',b'Response mic 1').replace(b'Lav R',b'Response mic 4')
    s.write_bytes(wave(raw,reference=REF,ixml=xml,rate=rate,rf64=rf64))
    req=dict(source_path=str(s),expected_sha256=sha(s.read_bytes()),dest_dir=str(d/'unused'),reference=MIC_REF,responses=MICS[:len(ir)],
      training_starts=starts[:2],heldout_start_sample=starts[2],excitation_frames=E,ir_frames=L,ridge_relative=1e-8,
      min_prediction_snr_db=65.,max_iterations=64)
    return s,req,caps,raw

def dense_cholesky(captures,L,ridge):
    # Independent finite linear-convolution normal matrix, explicitly
    # constructed from time-domain lagged products; no FFT/PCG. Dense
    # Cholesky avoids reproducing the native preconditioned solver.
    a=[c[0]for c in captures[:2]];energy=sum(dot(x,x)for x in a);lam=energy*ridge
    ac=[sum(dot(x[:len(x)-k],x[k:]) for x in a)for k in range(L)];ac[0]+=lam
    factor=[[0.]*L for _ in range(L)]
    for i in range(L):
        for j in range(i+1):
            v=ac[i-j]-dot(factor[i][:j],factor[j][:j]);factor[i][j]=math.sqrt(v)if i==j else v/factor[j][j]
    result=[]
    for m in range(len(captures[0][1])):
        b=[sum(dot(x[:len(x)-k],c[1][m][k:])for x,c in zip(a,captures[:2]))for k in range(L)]
        z=[0.]*L;h=[0.]*L
        for i in range(L):z[i]=(b[i]-dot(factor[i][:i],z[:i]))/factor[i][i]
        for i in reversed(range(L)):h[i]=(z[i]-math.fsum(factor[j][i]*h[j]for j in range(i+1,L)))/factor[i][i]
        result.append(h)
    return result

def external_room(d):
    import numpy as np
    from scipy.signal import resample_poly
    archive=Path(os.environ['KIMO_ROOM_REFERENCE_ARCHIVE']).resolve(strict=True)
    raw=archive.read_bytes();assert sha(raw)==ARCHIVE_SHA
    with zipfile.ZipFile(archive)as z:member=z.read(MEMBER)
    assert sha(member)==MEMBER_SHA
    p=d/MEMBER;p.write_bytes(member)
    (d/'PRAIRE-LICENSE.txt').write_bytes((ROOT/'docs'/'praire-data-license.txt').read_bytes())
    info=json.loads(subprocess.check_output(['ffprobe','-v','error','-select_streams','a:0','-show_streams','-of','json',str(p)]))['streams'][0]
    assert info['channels']==1 and info['sample_rate']=='44100' and info['duration_ts']==44100
    samples=np.frombuffer(ff(p),dtype='<f4').astype(np.float64);assert len(samples)==44100
    # The published data are real measured studio impulse response, not raw
    # excitation captures. Independently resample then take the explicit
    # causal support. Simulated PCM24 excitation+response captures below use
    # this exactly identified known filter, not pretend on-location recording.
    resampled=resample_poly(samples,160,147)
    L=32768;h=resampled[:L].tolist();assert len(h)==L
    return [h],dict(source=ARCHIVE_URL,archive_sha256=ARCHIVE_SHA,member=MEMBER,member_sha256=MEMBER_SHA,
     license='MIT, copyright 2023 TU Budapest PRAIRE',license_url='https://last.hit.bme.hu/en/praire',dataset_url='https://last.hit.bme.hu/en/documents/case-024-studio-w',
     original_samples=len(samples),original_rate=44100,explicit_resample='scipy.signal.resample_poly 160/147',support_frames=L,target_rate=48000,
     source_is_measured_room_ir=True,capture_is_simulated=True,no_gain_normalization=True)

def fft_oracle(captures,L,ridge):
    import numpy as np
    from scipy.signal import fftconvolve,correlate
    from scipy.sparse.linalg import LinearOperator,cg
    xs=[np.asarray(c[0],dtype=np.float64)for c in captures[:2]]
    lam=ridge*sum(np.dot(x,x)for x in xs)
    def adj(v,x):return correlate(v,x,mode='valid',method='fft')
    def at(a):return sum(adj(fftconvolve(x,a,mode='full'),x)for x in xs)+lam*a
    op=LinearOperator((L,L),matvec=at,dtype=np.float64);result=[]
    for m in range(len(captures[0][1])):
        b=sum(adj(np.pad(np.asarray(c[1][m]),(0,L-1)),x)for c,x in zip(captures[:2],xs))
        h,status=cg(op,b,rtol=2e-12,atol=0,maxiter=300);assert status==0,status
        assert np.linalg.norm(at(h)-b)/np.linalg.norm(b)<5e-12
        result.append(h.tolist())
    return result

def prediction(c,actual_h,m,large):
    x,y=c;y=y[m]
    if large:
        import numpy as np
        from scipy.signal import fftconvolve
        p=fftconvolve(np.asarray(x),np.asarray(actual_h),mode='full')[:len(y)].tolist()
    else:p=direct_conv(x,actual_h,len(y))
    e=[u-v for u,v in zip(y,p)];ae=dot(y,y);ee=dot(e,e)
    return p,dict(measured_rms=norm(y)/math.sqrt(len(y)),predicted_rms=norm(p)/math.sqrt(len(y)),residual_rms=norm(e)/math.sqrt(len(y)),
       snr_db=10*math.log10(ae/max(ee,ae*1e-30)),max_abs_residual=max(map(abs,e)),correlation=dot(y,p)/(norm(y)*norm(p)))

def actual_convolution(c,d,ir_path,h):
    # Existing real convolution graph receives new measured asset via its
    # ordinary pin contract. Novel impulse sequence uses all six discrete
    # speakers, and Kimo's complete actual print is independently compared.
    c('new_project',width=64,height=64,fps=25)
    marks=[(20+j*1231,j,(-1)**j*(SCALE//8))for j in range(6)]+[(777,0,SCALE//9),(47670,4,-SCALE//10)]
    src=d/'novel-diagnostic-impulses.wav';source(src,6,marks)
    a=c('import_media',path=str(src))['asset_id'];track=c('add_audio_clip',asset_id=a,start=0,duration=1.)['track_id']
    aid=c('import_media',path=str(ir_path))['asset_id'];i=c('inspect_surround_ir',asset_id=aid)
    assert i['layout']=='mono_common'and i['ir_frames']==len(h)
    insert=dict(i['insert'],anchor_sample=0,wet=1.,wet_gain_db=0.)
    c('set_surround_mix',graph={'routes':[{'track_id':track,'source':'native_5_1','bus':'room'}],'buses':[{'id':'room','stage':{'inserts':[insert]}}]})
    out=d/'actual-room-convolution.wav';r=c('export_surround_float_master',path=str(out))
    b=decode(out.read_bytes())[b'data'];assert b==ff(out)and len(b)==48000*6*4 and r['pcm_f32le_sha256']==sha(b)
    vals=[0.]*(48000*6)
    for start,ch,amplitude in marks:
        for k,v in enumerate(h[:48000-start]):vals[(start+k)*6+ch]+=amplitude/SCALE*v
    actual=[v[0]for v in struct.iter_unpack('<f',b)];expected=[f32(v)for v in vals]
    err=max(abs(x-y)for x,y in zip(actual,expected));assert err<1e-7,err
    exact_words=sum(b[i:i+4]==struct.pack('<f',v)for i,v in zip(range(0,len(b),4),expected))
    crop=d/'actual-room-crop.wav';c('export_surround_float_master',path=str(crop),start_frame=2,end_frame=20)
    cb=decode(crop.read_bytes())[b'data'];assert cb==b[2*1920*24:20*1920*24]==ff(crop)
    return dict(whole_pcm_bytes=len(b),whole_pcm_words=len(actual),exact_words=exact_words,max_error=err,payload_sha256=sha(b),crop_exact=True)

def check_case(c,d,ir,E,large=False):
    c('new_project',width=64,height=64,fps=25);state=c('get_project')
    src,req,caps,pcm=author(d,ir,E,rf64=large,large=large);dest=d/'measured';orig=src.read_bytes()
    r=c(TOOL,**(req|{'dest_dir':str(dest)}));assert r['actual_words_verified']and r['source_unchanged']and not r['project_changed']
    manifest=(dest/'manifest.json').read_bytes();m=json.loads(manifest);assert sha(manifest)==r['manifest_sha256']
    assert m['source']['container']==('RF64'if large else'WAVE') and m['source']['file_sha256']==sha(orig)
    assert m['source']['bwf']['time_reference_samples']==REF and m['ir_frames']==len(ir[0])
    assert not m['heldout_used_for_fit']and not m['delay_trimmed']and not m['gain_normalization_applied']
    L=req['ir_frames'];N,starts=design(L,E);begin=starts[0]-L+1;end=starts[-1]+N
    assert m['source_support_interleaved_pcm24_sha256']==sha(pcm[begin*12:end*12])
    for c0,start in zip(m['captures'],starts):
        assert c0['capture_bwf_time_reference']==REF+start and c0['capture_frames']==N
        assert c0['causal_handle_frames']==L-1 and c0['actual_support_sha256']==sha(pcm[(start-L+1)*12:(start+N)*12])
        assert c0['actual_reference_excitation_pcm24_sha256']==sha(b''.join(pcm[i*12+6:i*12+9]for i in range(start+GUARD,start+GUARD+E)))
    independent=fft_oracle(caps,L,req['ridge_relative'])if large else dense_cholesky(caps,L,req['ridge_relative'])
    rows=[];h0=None
    for j,o in enumerate(m['outputs']):
        path=dest/o['file'];actual=path.read_bytes();ch=decode(actual)
        assert set(ch)=={b'fmt ',b'fact',b'data'} and struct.unpack('<HHIIHHH',ch[b'fmt '])==(3,1,48000,192000,4,32,0)
        assert struct.unpack('<I',ch[b'fact'])==(L,) and sha(actual)==o['file_sha256']
        payload=ch[b'data'];assert sha(payload)==o['data_sha256']and payload==ff(path)and len(payload)==L*4
        h=[v[0]for v in struct.iter_unpack('<f',payload)];h0=h if h0 is None else h0
        expected=fwords(independent[j]);exact=sum(payload[a:a+4]==expected[a:a+4]for a in range(0,len(payload),4))
        err=max(abs(a-b)for a,b in zip(h,independent[j]));assert err<max(3e-8,max(map(abs,h))*7e-8),err
        # Ground truth known fixture response, distinct from finite-ridge oracle.
        truth_err=norm([a-b for a,b in zip(h,ir[j])])/norm(ir[j]);assert truth_err<2e-5,truth_err
        predicted=[];held=None;max_qc=0.
        for k,cap in enumerate(caps):
            p,calc=prediction(cap,h,j,large);qc=o['train_predictions'][k]if k<2 else o['heldout_prediction']
            assert qc['sample_frames']==N and qc['start_sample']==starts[k] and -1.<=qc['correlation']<=1.
            for key,val in calc.items():
                e=abs(val-qc[key]);assert e<1e-5,(key,e,val,qc[key]);max_qc=max(max_qc,e)
            predicted.append(calc)
            if k==2:held=p
        assert o['anchor_sample']==0 and o['actual_words_verified']and o['actual_float32_relative_normal_residual']<5e-6
        # Keep complete measured and independent predicted heldout waveform
        # as actual machine-readable evidence (not just a plot excerpt).
        (d/f'heldout-mic-{j+1}-prediction.f32').write_bytes(fwords(held))
        (d/f'heldout-mic-{j+1}-observed.f32').write_bytes(fwords(caps[2][1][j]))
        pos=max(range(L),key=lambda x:abs(h[x]));snippet=range(max(0,pos-80),min(L,pos+140))
        # Display representative actual waveform beyond the measured direct-path delay.
        preview_start=GUARD+pos+200
        rows.append(dict(physical=o['source_mic']['interleave_index'],sample_words=L,verified_bytes=len(payload),exact_oracle_words=exact,
           max_independent_tap_error=err,relative_known_ir_error=truth_err,iterations=o['iterations'],
           true_normal_residual=o['relative_true_normal_residual'],rounded_normal_residual=o['actual_float32_relative_normal_residual'],
           max_qc_error=max_qc,predictions=predicted,actual_impulse_peak_index=pos,
           peak_preview=dict(indices=list(snippet),known=[ir[j][i]for i in snippet],actual=[h[i]for i in snippet]),
           heldout_preview=dict(start_sample=preview_start,observed=caps[2][1][j][preview_start:preview_start+76],predicted=held[preview_start:preview_start+76])))
    assert c('get_project')==state and src.read_bytes()==orig
    conv=actual_convolution(c,d,dest/m['outputs'][0]['file'],h0)
    return dict(rows=rows,manifest_sha256=r['manifest_sha256'],conditioning=m['conditioning'],capture_frames=N,heldout_prediction_words=N*len(ir),convolution=conv),src,req

def race(c,d,src,req,competing):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    raw=src.read_bytes();st=src.stat();dest=d/('competing'if competing else'late')
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d if competing else src),0x100 if competing else 0x10)>=0
        fired=threading.Event()
        def react():
            if not select.select([fd],[],[],30)[0]:return
            event=os.read(fd,4096)
            if competing:
                if b'.kimo-recorder-channels-' not in event:return
                dest.mkdir();(dest/'sentinel').write_bytes(b'prior delivery')
            else:
                b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
            fired.set()
        t=threading.Thread(target=react,daemon=True);t.start();err=None
        try:c(TOOL,**(req|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        t.join(31);assert fired.is_set()and err,err
        if competing:assert ('exist'in err.lower()or'publish'in err.lower())and(dest/'sentinel').read_bytes()==b'prior delivery'and len(list(dest.iterdir()))==1,err
        else:assert 'reviewed room response source changed'in err and not dest.exists(),err
        assert not list(d.glob('.kimo-recorder-channels-*'));return True
    finally:
        os.close(fd)
        if not competing:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))

def proof(k,d):
    c=k.call;small=d/'dense';small.mkdir();ir=small_ir();case,src,req=check_case(c,small,ir,2048)
    c('new_project',width=64,height=64,fps=25);state=c('get_project');refusals=0;raw=src.read_bytes()
    def reject(a,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**a),phrase);assert not Path(a['dest_dir']).exists()and not list(small.glob('.kimo-recorder-channels-*')) and c('get_project')==state;refusals+=1
    reject(req|{'expected_sha256':'0'*64},'full SHA256')
    reject(req|{'reference':{'interleave_index':3,'recorder_channel_index':6}},'distinct explicit')
    reject(req|{'reference':{'interleave_index':3,'recorder_channel_index':8}},'actual physical iXML')
    reject(req|{'training_starts':[0,req['training_starts'][1]]},'preceding causal source handle')
    reject(req|{'heldout_start_sample':req['training_starts'][1]+1},'supports must be disjoint')
    for variant,phrase in [('varying','heldout whole-waveform prediction failed'),('duplicate','distinct independently captured'),('weak','insufficient actual excitation'),('narrow','frequency bands'),('silent_response','insufficient measured microphone'),('tail','decay guards exceed'),('clip','clip rail'),('guard','causal pre-handle'),('decay','exact zero guard'),('short','source support/decay invalid'),('rate','48 kHz')]:
        p,a,_,_=author(small,ir,2048,variant);reject(a,phrase)
    st=src.stat();b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(req,'full SHA256')
    finally:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    existing=small/'measured';prior={p.name:sha(p.read_bytes())for p in existing.iterdir()}
    refused(lambda:c(TOOL,**(req|dict(dest_dir=str(existing)))),'already exists');refusals+=1
    assert prior=={p.name:sha(p.read_bytes())for p in existing.iterdir()}
    real=None;provenance=None
    if os.environ.get('KIMO_VERIFY_ROOM_RESPONSE_REFERENCE')=='1':
        large=d/'measured-room';large.mkdir();rir,provenance=external_room(large);real,src,req=check_case(c,large,rir,65536,True)
    late=comp=False
    if os.environ.get('KIMO_VERIFY_ROOM_RESPONSE_RACE')=='1':
        c('new_project',width=64,height=64,fps=25);before=c('get_project');late=race(c,src.parent,src,req,False);refusals+=1;comp=race(c,src.parent,src,req,True);refusals+=1;assert c('get_project')==before
    cases={'dense':case};
    if real:cases['measured_room_simulated_capture']=real
    rows=[r for case in cases.values()for r in case['rows']]
    result=dict(cases=cases,measured_rir_provenance=provenance,verified_ir_payload_bytes=sum(r['verified_bytes']for r in rows),
      verified_ir_words=sum(r['sample_words']for r in rows),exact_independent_ir_words=sum(r['exact_oracle_words']for r in rows),max_independent_tap_error=max(r['max_independent_tap_error']for r in rows),
      max_known_ir_relative_error=max(r['relative_known_ir_error']for r in rows),minimum_heldout_snr_db=min(r['predictions'][2]['snr_db']for r in rows),
      full_heldout_prediction_words=sum(c['heldout_prediction_words']for c in cases.values()),
      verified_actual_convolution_bytes=sum(c['convolution']['whole_pcm_bytes']for c in cases.values()),
      max_actual_convolution_error=max(c['convolution']['max_error']for c in cases.values()),refusals=refusals,late_source_race=late,competing_destination_preserved=comp,technical_signals_only=True)
    print(json.dumps({k:v for k,v in result.items()if k not in ('cases','measured_rir_provenance')}));return result

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',str(ROOT/'target'/'release'/('kimo-mcp.exe'if os.name=='nt'else'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-room-response-')as t,Kimo(str(exe),timeout=300)as k:proof(k,Path(t))

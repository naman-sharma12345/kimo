"""Actual reviewed same-recorder fractional microphone alignment.
Independently authored deterministic broadband engineering noise only.
Whole native BWF sample/clock/identity and optional independently computed
complex-free direct correlation/sinc reference. No music or source inference.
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

from production_bwf_stdio import Kimo,ROOT,refused,wave,track_xml,bext,sha
from native_sound_bed_reel_stdio import container_chunks
from mcp_client import KimoError

TOOL='align_verified_native_mic_phase'
SCALE=8388608
START=401
COUNT=12288
MAX_LAG=64
REFERENCE=3
TARGETS=(1,4)
PASSTHROUGH=2
RECORDER={1:2,2:4,3:9,4:6}
LAGS={1:3.375,4:-7.625}
GAINS={1:.78,4:-.62}

def words(a):return b''.join(int(v).to_bytes(3,'little',signed=True)for v in a)
def fwords(a):return b''.join(struct.pack('<f',v)for v in a)
def f32(v):return struct.unpack('<f',struct.pack('<f',v))[0]

def fixture(d,rate,rf64,variant='normal'):
    rng=random.Random(147321)
    # Dense random-phase inharmonic broadband engineering noise. No
    # melody, rhythmic phrase, music recording or inferred sound source.
    frequencies=[.045+.345*rng.random()for _ in range(36)]
    phases=[math.tau*rng.random()for _ in frequencies]
    amps=[.014+.006*rng.random()for _ in frequencies]
    n=START+COUNT+MAX_LAG+65+93
    def analytic(i):
        if variant=='periodic':return .28*math.sin(math.tau*i/20)
        return sum(a*math.sin(math.tau*f*i+p)for f,p,a in zip(frequencies,phases,amps))
    vals=[[]for _ in range(4)]
    for i in range(n):
        ref=0. if variant=='silent'else analytic(i)
        d1=LAGS[1]+(2.25 if variant=='varying'and i>START+6500 else 0.)
        t1=GAINS[1]*analytic(i-d1);t4=GAINS[4]*analytic(i-LAGS[4])
        p=.025*math.sin(math.tau*.137*i+.1)+(.2 if i==START+222 else 0)
        for x,v in zip(vals,(t1,p,ref,t4)):x.append(round(v*SCALE))
    assert min(min(x)for x in vals)>=-SCALE and max(max(x)for x in vals)<SCALE
    ref=(1<<32)-10 if rate==96000 else 640000123
    raw=words(v for i in range(n)for row in vals for v in [row[i]])
    p=d/(variant+'-poly.wav');p.write_bytes(wave(raw,reference=ref,ixml=track_xml(ref,rate=rate),rate=rate,rf64=rf64))
    req=dict(source_path=str(p),expected_sha256=sha(p.read_bytes()),dest_dir=str(d/'never'),
             start_sample=START,sample_frames=COUNT,
             reference=dict(interleave_index=REFERENCE,recorder_channel_index=RECORDER[REFERENCE]),
             targets=[dict(interleave_index=ch,recorder_channel_index=RECORDER[ch],allow_polarity_flip=(ch==4))for ch in TARGETS],
             pass_through=[dict(interleave_index=PASSTHROUGH,recorder_channel_index=RECORDER[PASSTHROUGH])],
             calibration_windows=[dict(start_sample=START+i,sample_frames=1024)for i in (600,4000)],
             heldout_windows=[dict(start_sample=START+i,sample_frames=1024)for i in (8500,10500)],
             max_lag_samples=MAX_LAG,min_correlation=.995,min_peak_margin=.06,max_window_disagreement_q256=4)
    return p,vals,ref,req

def centered(x):
    m=math.fsum(x)/len(x);return [v-m for v in x]

def corr(a,b):
    x,y=centered(a),centered(b)
    return math.fsum(u*v for u,v in zip(x,y))/math.sqrt(math.fsum(v*v for v in x)*math.fsum(v*v for v in y))

def rms(x):return math.sqrt(math.fsum(v*v for v in x)/len(x))

def independent_kernel(phase):
    import numpy as np
    if phase==0:
        h=np.zeros(130);h[64]=1.;return h
    frac=phase/256.;d=np.arange(-64,66,dtype=np.float64)-frac
    h=np.sinc(d)*np.i0(8.6*np.sqrt(np.maximum(0.,1-(d/65)**2)))/np.i0(8.6)
    return h/h.sum()

def prepare_oracle(vals):
    import numpy as np
    kernels=np.stack([independent_kernel(i)for i in range(256)])
    return np.array(vals,dtype=np.float64)/SCALE,kernels

def independent_fit(reference,target,w,maxlag,kernels):
    """Independently measure the entire integer and fine q256 candidate
    neighbourhood by direct actual sinc sample matrices. No Gram prefix
    optimization from the native source."""
    import numpy as np
    from numpy.lib.stride_tricks import sliding_window_view
    i=w['start_sample'];n=w['sample_frames'];x=reference[i:i+n];x=x-x.mean();ex=np.dot(x,x)
    vals=[]
    for d in range(-maxlag,maxlag+1):
        y=target[i+d:i+d+n];y=y-y.mean()
        vals.append(float(np.dot(x,y)/np.sqrt(ex*np.dot(y,y))))
    best=max(range(-maxlag,maxlag+1),key=lambda q:(abs(vals[q+maxlag]),-abs(q),-q))
    runner=max((j for j in range(-maxlag,maxlag+1)if abs(j-best)>2),key=lambda j:(abs(vals[j+maxlag]),-j))
    lo=max(best*256-256,-maxlag*256);hi=min(best*256+256,maxlag*256)
    matrix=sliding_window_view(target,130)
    scores={}
    for shift in range(lo//256,hi//256+1):
        qs=np.arange(max(lo,shift*256),min(hi,shift*256+255)+1)
        Y=matrix[i+shift-64:i+shift-64+n]@kernels[qs%256].T
        Y=Y-Y.mean(axis=0)
        g=(x@Y)/np.sqrt(ex*np.einsum('ij,ij->j',Y,Y))
        scores.update((int(q),float(v))for q,v in zip(qs,g))
    q=max(scores,key=lambda q:(abs(scores[q]),-abs(q),-q))
    return dict(coarse_lag_samples=best,coarse_signed_correlation=vals[best+maxlag],runner_up_lag_samples=runner,
                runner_up_abs_correlation=abs(vals[runner+maxlag]),measured_delay_q256=q,measured_signed_correlation=scores[q],fine_candidate_count=len(scores))

def independent_output(x,q,pol,kernels):
    import numpy as np
    from numpy.lib.stride_tricks import sliding_window_view
    d,phase=divmod(q,256)
    if not phase:return (pol*x[START+d:START+d+COUNT]).astype('<f4')
    a=START+d-64;rows=sliding_window_view(x[a:a+COUNT+129],130)
    return (pol*np.einsum('ij,j->i',rows,kernels[phase])).astype('<f4')

def native_case(c,d,rate,rf64,external):
    src,vals,ref,req=fixture(d,rate,rf64)
    original=src.read_bytes();state=c('get_project')
    dst=d/'aligned';result=c(TOOL,**(req|dict(dest_dir=str(dst))))
    manifest=json.loads((dst/'manifest.json').read_bytes());assert sha((dst/'manifest.json').read_bytes())==result['manifest_sha256']
    assert manifest['schema']=='kimo.native-production-mic-phase-alignment.1' and manifest['outputs']==result['outputs']
    assert manifest['source']['file_sha256']==sha(original) and manifest['source']['bwf']['umid_hex']is not None
    assert not manifest['derived_ixml_written'] and manifest['derived_umid_and_loudness_cleared']
    assert not result['project_changed'] and result['actual_words_verified'] and result['source_unchanged'] and not result['gain_normalization_applied']
    guard=MAX_LAG+65;start=START-guard;end=START+COUNT+guard
    payload=words(v for i in range(start,end)for row in vals for v in [row[i]])
    assert manifest['source_support_start_sample']==start and manifest['source_support_sample_frames']==end-start
    assert manifest['source_support_interleaved_pcm24_sha256']==sha(payload)
    total=exact_untouched=exact_target=0;maxerr=max_corr_err=0.;alignments=[];actual={}
    arrays,kernels=prepare_oracle(vals)if external else(None,None)
    for row,ch in zip(result['outputs'],(REFERENCE,*TARGETS,PASSTHROUGH)):
        assert row['mic']==dict(interleave_index=ch,recorder_channel_index=RECORDER[ch])
        assert row['source_declared_track']['interleave_index']==ch and row['source_declared_track']['channel_index']==RECORDER[ch]
        assert row['source_crop_physical_pcm24_sha256']==sha(words(vals[ch-1][START:START+COUNT]))
        p=dst/row['file'];raw=p.read_bytes();chunks,at,ds=container_chunks(raw);assert ds is None and set(chunks)=={b'fmt ',b'bext',b'fact',b'data'}
        assert struct.unpack('<HHIIHHH',chunks[b'fmt '])==(3,1,rate,rate*4,4,32,0)
        assert struct.unpack('<I',chunks[b'fact'])==(COUNT,)
        assert struct.unpack_from('<QH',chunks[b'bext'],338)==(ref+START,2)
        assert chunks[b'bext'][288:320]==bytes(32) and chunks[b'bext'][348:412]==bytes(64)
        assert struct.unpack_from('<5H',chunks[b'bext'],412)==(0x7fff,)*5
        assert chunks[b'bext'][256:288]==bext(ref,rate)[256:288] and chunks[b'bext'][320:338]==bext(ref,rate)[320:338]
        assert b'IEEE FLOAT32 reviewed mic phase alignment' in chunks[b'bext'][602:]
        assert (row['file_bytes'],row['file_sha256'],row['header_sha256'],row['data_sha256'])==(len(raw),sha(raw),sha(raw[:at]),sha(chunks[b'data']))
        ff=subprocess.check_output(['ffmpeg','-v','error','-xerror','-i',str(p),'-map','0:a:0','-c:a','pcm_f32le','-f','f32le','-'])
        assert ff==chunks[b'data'] and len(ff)==COUNT*4
        v=[a[0]for a in struct.iter_unpack('<f',ff)];actual[ch]=v
        assert row['actual_peak_linear']==max(map(abs,v)) and row['over_unity_words']==sum(abs(x)>1 for x in v)
        if ch not in TARGETS:
            assert ff==fwords(x/SCALE for x in vals[ch-1][START:START+COUNT])
            assert row['reference_or_passthrough_exact'] and row['alignment'] is None
            exact_untouched+=COUNT
        else:
            fit=row['alignment'];q=round(LAGS[ch]*256);pol=1 if GAINS[ch]>0 else -1
            assert row['delay_q256']==fit['delay_q256']==q,(rate,ch,fit)
            assert row['polarity']==fit['polarity']==pol and fit['cross_window_max_disagreement_q256']==0
            local_exact=0
            if external:
                want=independent_output(arrays[ch-1],q,pol,kernels)
                import numpy as np
                got=np.frombuffer(ff,dtype='<f4')
                err=float(np.max(np.abs(want.astype(np.float64)-got.astype(np.float64))))
                maxerr=max(maxerr,err);local_exact=int(np.count_nonzero(want.view('<u4')==got.view('<u4')));exact_target+=local_exact
                assert err<1.5e-7,(rate,ch,err)
                for label in ('calibration','heldout'):
                    for native,w in zip(fit[label+'_fits'],req[label+'_windows']):
                        independent=independent_fit(arrays[REFERENCE-1],arrays[ch-1],w,MAX_LAG,kernels)
                        for key in ('coarse_lag_samples','runner_up_lag_samples','measured_delay_q256','fine_candidate_count'):
                            assert native[key]==independent[key],(rate,ch,label,key,native[key],independent[key])
                        for key in ('coarse_signed_correlation','runner_up_abs_correlation','measured_signed_correlation'):
                            e=abs(native[key]-independent[key]);max_corr_err=max(max_corr_err,e);assert e<1e-8,(key,e)
            refout=[x/SCALE for x in vals[REFERENCE-1][START:START+COUNT]]
            target_before=[x/SCALE for x in vals[ch-1][START:START+COUNT]]
            gain=abs(GAINS[ch])
            # Actual native output, not optimizer-only status. The known
            # source gain is used only for evaluating coherent sum error.
            e0=math.fsum((v-gain*r)**2 for v,r in zip(target_before,refout))
            e1=math.fsum((v-gain*r)**2 for v,r in zip(actual[ch],refout))
            improvement=10*math.log10(e0/e1)
            assert improvement>65.,(rate,ch,improvement)
            for label in ('calibration','heldout'):
                for check,w in zip(fit[label+'_checks'],req[label+'_windows']):
                    i=w['start_sample']-START;n=w['sample_frames'];r=refout[i:i+n];y=actual[ch][i:i+n];z=target_before[i:i+n]
                    a,b=corr(r,z),corr(r,y)
                    assert abs(check['before_signed_correlation']-a)<1e-10 and abs(check['after_corrected_correlation']-b)<1e-8 and b>.99999
                    before=rms([u+v for u,v in zip(centered(r),centered(z))])
                    after=rms([u+v for u,v in zip(centered(r),centered(y))])
                    assert abs(before-check['centered_coherent_sum_before_rms'])<1e-8 and abs(after-check['centered_coherent_sum_after_rms'])<1e-8
            alignments.append(dict(physical=ch,recorder=RECORDER[ch],delay_q256=q,delay_samples=q/256.,polarity=pol,
                                   coherent_waveform_error_reduction_db=improvement,before_correlation=corr(refout,target_before),
                                   after_correlation=corr(refout,v),before_sum_rms=rms([u+v for u,v in zip(refout,target_before)]),
                                   after_sum_rms=rms([u+v for u,v in zip(refout,v)]),full_reconstruction_exact_count=local_exact))
        total+=len(ff)
    assert c('get_project')==state and src.read_bytes()==original
    # Retain actual before/after sample snippets for the measured panel.
    a=1200;b=a+65;reference=actual[REFERENCE][a:b]
    previews={str(ch):dict(reference=reference,actual_before=[x/SCALE for x in vals[ch-1][START+a:START+b]],actual_after=actual[ch][a:b],gain=abs(GAINS[ch]))for ch in TARGETS}
    return dict(verified_payload_bytes=total,exact_reference_passthrough_words=exact_untouched,exact_target_words=exact_target,
                max_independent_linear_error=maxerr,max_independent_correlation_error=max_corr_err,alignments=alignments,
                previews=previews,manifest_sha256=result['manifest_sha256']),src,req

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
                dest.mkdir();(dest/'sentinel').write_bytes(b'prior release')
            else:
                b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
            fired.set()
        t=threading.Thread(target=react,daemon=True);t.start();err=None
        try:c(TOOL,**(req|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        t.join(31);assert fired.is_set() and err,err
        if competing:
            assert 'exist'in err.lower()or'publish'in err.lower(),err
            assert (dest/'sentinel').read_bytes()==b'prior release' and len(list(dest.iterdir()))==1
        else:assert 'reviewed mic alignment source changed'in err and not dest.exists(),err
        assert not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:
        os.close(fd)
        if not competing:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))

def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25);state=c('get_project')
    external=os.environ.get('KIMO_VERIFY_MIC_ALIGNMENT_REFERENCE')=='1'
    cases={};inputs={}
    for rate,rf64 in ((48000,False),(96000,True)):
        q=d/str(rate);q.mkdir();cases[str(rate)],src,req=native_case(c,q,rate,rf64,external);inputs[rate]=(q,src,req)
    q,src,req=inputs[48000];no=Path(req['dest_dir']);raw=src.read_bytes();refusals=0
    def reject(a,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**a),phrase)
        assert not no.exists() and not list(q.glob('.kimo-recorder-channels-*')) and c('get_project')==state
        refusals+=1
    def modified(fn):
        a=copy.deepcopy(req);fn(a);return a
    reject(req|dict(expected_sha256='0'*64),'full SHA256')
    reject(modified(lambda a:a['targets'][0].update(recorder_channel_index=7)),'actual physical iXML')
    reject(modified(lambda a:a['targets'][1].update(interleave_index=1)),'distinct explicit physical')
    reject(req|dict(start_sample=MAX_LAG+64),'full physical signed-lag/FIR source handles')
    reject(req|dict(sample_frames=COUNT+200),'actual source support/handles invalid')
    reject(modified(lambda a:a['heldout_windows'][0].update(start_sample=START+4000+1024+1)),'disjoint independent full search/FIR supports')
    reject(modified(lambda a:a['targets'][1].update(allow_polarity_flip=False)),'inverted measured polarity')
    for variant,phrase in [('varying','windows disagree'),('periodic','ambiguous competing peak'),('silent','insufficient non-DC signal')]:
        p,_,_,a=fixture(q,48000,False,variant)
        reject(a,phrase)
    # Real same-stat source payload edit refused before output publication.
    st=src.stat();b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(req,'full SHA256')
    finally:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    existing=q/'aligned';old={p.name:sha(p.read_bytes())for p in existing.iterdir()}
    refused(lambda:c(TOOL,**(req|dict(dest_dir=str(existing)))),'already exists');refusals+=1
    assert old=={p.name:sha(p.read_bytes())for p in existing.iterdir()}
    late=comp=False
    if os.environ.get('KIMO_VERIFY_MIC_ALIGNMENT_RACE')=='1':
        q,src,req=inputs[96000];late=race(c,q,src,req,False);refusals+=1
        comp=race(c,q,src,req,True);refusals+=1
    assert c('get_project')==state
    result=dict(cases=cases,verified_payload_bytes=sum(v['verified_payload_bytes']for v in cases.values()),
                exact_reference_passthrough_words=sum(v['exact_reference_passthrough_words']for v in cases.values()),
                exact_target_words=sum(v['exact_target_words']for v in cases.values()),
                max_independent_linear_error=max(v['max_independent_linear_error']for v in cases.values()),
                max_independent_correlation_error=max(v['max_independent_correlation_error']for v in cases.values()),
                refusals=refusals,independent_oracle=external,late_source_race=late,competing_destination_preserved=comp,
                technical_fixture=True)
    print(json.dumps({k:v for k,v in result.items()if k!='cases'}));return result

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-mic-phase-')as td,Kimo(str(exe),timeout=300)as k:proof(k,Path(td))

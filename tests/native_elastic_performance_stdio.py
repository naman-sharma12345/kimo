"""Reviewed protected sample islands / endpoint-anchored elastic WSOLA.
Original technical engineering partials and optional actual CC0 speech.
Independent actual whole PCM assembler with direct overlap and path oracle.
"""
import copy
import ctypes
import io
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
import time
import wave as wave_std

from production_bwf_stdio import Kimo, ROOT, refused, wave, track_xml, sha, decode
from mcp_client import KimoError

TOOL='conform_verified_native_elastic_performance'
RATE=48000;SCALE=8388608;HOP=720;TOL=384;MIN=.8;BEAM=4;KEEP=4
REF=650000023;TARGET=880000137;START=97
MIC1={'interleave_index':1,'recorder_channel_index':2};MIC3={'interleave_index':3,'recorder_channel_index':9}
VOICE_SHA='2e179b09912bbdaef3c5cafc3ec14cbce0236b1b4342916912963167dcda6136'
VOICE_URL='https://upload.wikimedia.org/wikipedia/commons/5/5b/LL-Q1860_%28eng%29-Vealhurl-reported_speech.wav'
VOICE_PAGE='https://commons.wikimedia.org/wiki/File:LL-Q1860_(eng)-Vealhurl-reported_speech.wav'

def f32(v):return struct.unpack('<f',struct.pack('<f',v))[0]
def fwords(v):return b''.join(struct.pack('<f',x)for x in v)
def words(v):return b''.join(int(x).to_bytes(3,'little',signed=True)for x in v)
def ff(path):return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_f32le','-f','f32le','-'])
def partition(n):
    k=(n+HOP-1)//HOP;base,extra=divmod(n,k);return [base+(i<extra)for i in range(k)]
def dot(a,b):return math.fsum(x*y for x,y in zip(a,b))
def rise(j,n):return f32(math.sin(math.pi/2*(j+.5)/n)**2)
def periodic(n):
    # Inharmonic phases of a fixed diagnostic harmonic-rich periodic
    # waveform, not musical composition or an identified voice.
    return [2*round(SCALE*.5*(.16*math.sin(math.tau*i/400+.3)+.07*math.sin(math.tau*3*i/400+.9)+.028*math.sin(math.tau*7*i/400+1.4)))for i in range(n)]
def plan_synthetic():
    spans=[dict(mode='copy',source_frames=401,target_frames=401),dict(mode='elastic',source_frames=8000,target_frames=8800),
       dict(mode='copy',source_frames=577,target_frames=577),dict(mode='elastic',source_frames=7600,target_frames=7200),dict(mode='copy',source_frames=333,target_frames=333)]
    signal=[];rng=random.Random(41443)
    for i,s in enumerate(spans):
        n=s['source_frames']
        if s['mode']=='copy':
            a=[2*rng.randint(-3000,3000)for _ in range(n)];a[n//2]=SCALE//2 if i!=2 else -SCALE//2
        else:a=periodic(n)
        signal+=a
    return spans,signal

def author(d,spans,mono,variant='normal',single=False,rf64=True):
    selected=[MIC1]if single else [MIC3,MIC1] # explicit request reordered to verify canonical physical sort
    mics=[mono]if single else [mono,[-int(v)//2 for v in mono]]
    total=START+len(mono)+91;physical=[[0]*total for _ in range(4)]
    for i,v in enumerate(mono):physical[0][START+i]=v
    for i,v in enumerate(mics[-1] if not single else [0]*len(mono)):physical[2][START+i]=v
    physical[0][START-1]=SCALE//3;physical[0][START+len(mono)]=-SCALE//4
    if variant=='transient':physical[0][START+spans[0]['source_frames']+1800]=SCALE-100
    if variant in ('discordant','dc-discordant'):
        rng=random.Random(7177);a=START+spans[0]['source_frames'];b=a+spans[1]['source_frames'];dc=400000 if variant=='dc-discordant'else 0
        physical[2][a:b]=[dc+rng.randrange(-15000,15000)for _ in range(b-a)]
    if variant=='short':physical=[a[:START+len(mono)-1]for a in physical]
    raw=words(v for row in zip(*physical)for v in row);p=d/(variant+'-performance.wav');rate=96000 if variant=='rate'else RATE
    xml=track_xml(REF,rate=rate);p.write_bytes(wave(raw,reference=REF,ixml=xml,rate=rate,rf64=rf64))
    req=dict(source_path=str(p),expected_sha256=sha(p.read_bytes()),dest_dir=str(d/'unused'),source_start_sample=START,target_bwf_time_reference=str(TARGET),microphones=selected,spans=spans,min_overlap_correlation=MIN)
    return p,req,physical,raw

def scalar_score(rows,a,b,n,stride=1):
    """Independent direct sums in sample domain, actual selected physical
    mic order. Verifies every native chosen overlap at full rate."""
    per=[];count=(n+stride-1)//stride;quiet=(1e-4*SCALE)**2*count
    for seq in rows:
        u=seq[a:a+n:stride];v=seq[b:b+n:stride];aa=dot(u,u);bb=dot(v,v)
        if aa<=quiet and bb<=quiet:continue
        if aa<=quiet or bb<=quiet:return None
        ratio=math.sqrt(bb/aa)
        if not .5<=ratio<=2:return None
        rho=max(-1.,min(1.,dot(u,v)/math.sqrt(aa*bb)))
        # Independent direct centering rather than native sum correction.
        mu=math.fsum(u)/count;mv=math.fsum(v)/count;uc=[x-mu for x in u];vc=[x-mv for x in v];ea=dot(uc,uc);eb=dot(vc,vc)
        if abs(mu-mv)>max(1e-4*SCALE,.25*math.sqrt(max(ea,eb)/count)):return None
        if ea<=quiet and eb<=quiet:ac=1.
        elif ea<=quiet or eb<=quiet or not .5<=math.sqrt(eb/ea)<=2:return None
        else:ac=max(-1.,min(1.,dot(uc,vc)/math.sqrt(ea*eb)))
        per.append(min(rho,ac))
    return dict(minimum=min(per)if per else 1.,mean=sum(per)/len(per)if per else 1.,quiet=not per)

def reference_path(rows,S,T,threshold):
    """Independent NumPy direct window-matrix search. Each candidate's
    complete dot/energy per physical mic is computed, not native beam code.
    Selection policy is the explicit deterministic documented bounded beam.
    """
    import numpy as np
    from numpy.lib.stride_tricks import sliding_window_view
    x=np.array(rows,dtype=np.float64);lens=partition(T);pen=len(lens)-2;anchor=S-lens[pen]-lens[-1];at=T-lens[pen]-lens[-1];written=lens[0]
    beam=[([0],1.,0.,0)]
    def scores(template,positions,length,stride):
        positions=np.asarray(positions,dtype=np.int64);vals=[];means=[]
        win=sliding_window_view(x,length,axis=1)[:,positions,::stride];y=x[:,template:template+length:stride]
        a=np.einsum('ij,ij->i',y,y);b=np.einsum('ijk,ijk->ij',win,win);ab=np.einsum('ijk,ik->ij',win,y)
        low=(1e-4*SCALE)**2*len(y[0]);qa=a[:,None]<=low;qb=b<=low;bad=np.any(qa!=qb,axis=0)
        active=~qa&~qb;ratio=np.sqrt(np.divide(b,a[:,None],out=np.ones_like(b),where=a[:,None]>0));bad|=np.any(active&((ratio<.5)|(ratio>2)),axis=0)
        corr=np.clip(np.divide(ab,np.sqrt(a[:,None]*b),out=np.ones_like(b),where=active),-1,1)
        mu=y.mean(axis=1);mv=win.mean(axis=2);yc=y-mu[:,None];wc=win-mv[:,:,None]
        aa=np.einsum('ij,ij->i',yc,yc);bb=np.einsum('ijk,ijk->ij',wc,wc);ab2=np.einsum('ijk,ik->ij',wc,yc)
        aqa=aa[:,None]<=low;aqb=bb<=low;ac_active=active&~aqa&~aqb
        bad|=np.any(active&(aqa!=aqb),axis=0)
        ar=np.sqrt(np.divide(bb,aa[:,None],out=np.ones_like(bb),where=aa[:,None]>0));bad|=np.any(ac_active&((ar<.5)|(ar>2)),axis=0)
        bad|=np.any(active&(np.abs(mu[:,None]-mv)>np.maximum(1e-4*SCALE,.25*np.sqrt(np.maximum(aa[:,None],bb)/len(y[0])))),axis=0)
        ac=np.clip(np.divide(ab2,np.sqrt(aa[:,None]*bb),out=np.ones_like(bb),where=ac_active),-1,1)
        corr=np.minimum(corr,ac)
        minimum=np.min(corr,axis=0);counts=active.sum(axis=0);mean=np.divide((corr*active).sum(axis=0),counts,out=np.ones_like(minimum),where=counts>0)
        return [(int(p),float(v),float(m))for p,v,m,bad0 in zip(positions,minimum,mean,bad)if not bad0]
    def rank_candidate(v,nom):return(-v[1],-v[2],abs(v[0]-nom),v[0])
    def rank_path(v):return(-v[1],-v[2],v[3],v[0])
    for i in range(1,pen+1):
        nom=(written*anchor+at//2)//at;next_paths={}
        remaining=sum(v//4 for v in lens[i:pen])
        for path,minimum,total,dist in beam:
            prev=path[-1];template=prev+lens[i-1]
            if i==pen:
                candidates=[] if not prev+lens[i-1]//4<=anchor<=prev+2*lens[i-1] else scores(template,[anchor],lens[i],1)
            else:
                lo=max(0,nom-TOL,prev+lens[i-1]//4);hi=min(nom+TOL,prev+2*lens[i-1],S-lens[i]-lens[i+1],anchor-remaining)
                if lo>hi:continue
                coarse=sorted(scores(template,list(range(lo,hi+1)),lens[i],4),key=lambda v:rank_candidate(v,nom))[:KEEP]
                pp={min(hi,max(lo,nom)),min(hi,max(lo,template))}
                for v in coarse:pp.update(range(max(lo,v[0]-2),min(hi,v[0]+2)+1))
                candidates=sorted(scores(template,sorted(pp),lens[i],1),key=lambda v:rank_candidate(v,nom))[:KEEP]
            for p,v,avg in candidates:
                if v<threshold:continue
                entry=(path+[p],min(minimum,v),total+v,dist+abs(p-nom))
                if p not in next_paths or rank_path(entry)<rank_path(next_paths[p]):next_paths[p]=entry
        beam=sorted(next_paths.values(),key=rank_path)[:BEAM]
        if not beam:return None
        written+=lens[i]
    path,minimum,total,dist=beam[0];return path+[S-lens[-1]],minimum

def independent_assemble(rows,req,manifest,external=False):
    """Full per-channel output word oracle from actual verified source
    samples and independently evaluated reported grain path. Full-rate
    endpoint/coherence checked; optional separate direct matrix beam replay.
    """
    expected=[[]for _ in rows];protected=0;endpoint=0;max_corr_error=0.;path_replays=0;paths_exact=0;src_at=0;target_at=0;summary=[]
    for span,m in zip(req['spans'],manifest['spans']):
        S=span['source_frames'];T=span['target_frames'];x=[r[src_at:src_at+S]for r in rows]
        assert m['source_start_sample']==START+src_at and m['target_start_sample']==target_at and m['target_bwf_time_reference']==TARGET+target_at
        assert m['source_frames']==S and m['target_frames']==T
        if span['mode']=='copy':
            protected+=S*len(rows);actual=[[v/SCALE for v in r]for r in x];assert m['exact_copy_frames']==S
        else:
            lens=partition(T);z=m['grains'];positions=[g['source_start_sample']for g in z];assert len(lens)==len(z)
            assert positions[0]==0 and positions[-2]==S-lens[-2]-lens[-1]and positions[-1]==S-lens[-1];assert [g['output_frames']for g in z]==lens
            endpoint+=(lens[0]+lens[-1])*len(rows);assert m['exact_copy_frames']==lens[0]+lens[-1]
            actual=[[]for _ in rows];at=0;weakest=1.
            for i,(n,g,p)in enumerate(zip(lens,z,positions)):
                assert g['output_start_sample']==at and 0<=p<=S-n
                if 0<i<len(z)-1:
                    a=positions[i-1]+lens[i-1];q=scalar_score(x,a,p,n);assert q is not None and q['minimum']>=req['min_overlap_correlation']-1e-12
                    for key in ('minimum','mean'):max_corr_error=max(max_corr_error,abs(q[key]-g['overlap'][key]));assert abs(q[key]-g['overlap'][key])<1e-11
                    assert q['quiet']==g['overlap']['quiet'];weakest=min(weakest,q['minimum'])
                    for j,r in enumerate(x):
                        for k in range(n):
                            w=rise(k,n);v=r[a+k];u=r[p+k];actual[j].append(f32((v*(1-w)+u*w)/SCALE))
                else:
                    assert g['overlap'] is None
                    for j,r in enumerate(x):actual[j].extend(v/SCALE for v in r[p:p+n])
                at+=n
            assert abs(weakest-m['minimum_overlap_correlation'])<1e-11
            if external:
                path_replays+=1;ref=reference_path(x,S,T,req['min_overlap_correlation']);assert ref is not None
                if ref[0]==positions:paths_exact+=1
                # Periodic exact ties need not choose the same position in
                # two independent floating summation orders. Require the
                # actual path's worst full-rate coherence to be no worse.
                assert weakest>=ref[1]-1e-9,(weakest,ref[1],positions,ref[0])
            summary.append(dict(source_start=src_at,target_start=target_at,source_frames=S,target_frames=T,minimum_overlap=weakest,grain_count=len(z),source_starts=positions))
        for j,(r,v)in enumerate(zip(x,actual)):
            assert len(v)==T and v[0]==r[0]/SCALE and v[-1]==r[-1]/SCALE;expected[j].extend(v)
        src_at+=S;target_at+=T
    return expected,dict(protected_exact_words=protected,elastic_endpoint_exact_words=endpoint,max_independent_overlap_error=max_corr_error,full_independent_path_replays=path_replays,exact_independent_path_count=paths_exact,elastic_spans=summary)

def check_case(c,d,spans,signal,external=False,single=False):
    src,req,physical,pcm=author(d,spans,signal,single=single,rf64=single);dest=d/'conformed';initial=src.read_bytes();state=c('get_project')
    r=c(TOOL,**(req|dict(dest_dir=str(dest))));assert r['source_unchanged']and r['actual_words_verified']and not r['project_changed']
    md=(dest/'manifest.json').read_bytes();m=json.loads(md);assert sha(md)==r['manifest_sha256']and m['source']['file_sha256']==sha(initial)
    assert m['source_start_sample']==START and m['source_frames']==len(signal)and m['source_bwf_time_reference']==REF+START and m['target_bwf_time_reference']==TARGET
    assert m['source_support_pcm24_sha256']==sha(pcm[START*12:(START+len(signal))*12])and m['source_acquisition_clock_preserved_in_manifest'] and not m['derived_ixml_written']
    selected=[1]if single else [1,3];source=[physical[i-1][START:START+len(signal)]for i in selected]
    expected,summary=independent_assemble(source,req,m,external);T=sum(s['target_frames']for s in spans);assert m['target_frames']==T
    actual=[];all_words=0;exact=0;max_err=0.
    for i,o in enumerate(m['outputs']):
        p=dest/o['file'];b=p.read_bytes();ch=decode(b);assert sha(b)==o['file_sha256'] and o['source_mic']['interleave_index']==selected[i]
        assert struct.unpack('<HHIIHHH',ch[b'fmt '])==(3,1,48000,192000,4,32,0)and struct.unpack('<I',ch[b'fact'])==(T,)
        assert struct.unpack_from('<Q',ch[b'bext'],338)[0]==TARGET and b'iXML' not in ch
        v=ch[b'data'];assert v==ff(p)and len(v)==4*T and sha(v)==o['data_sha256']
        want=fwords(expected[i]);exact+=sum(v[j:j+4]==want[j:j+4]for j in range(0,len(v),4));a=[x[0]for x in struct.iter_unpack('<f',v)];actual.append(a)
        err=max(abs(x-y)for x,y in zip(a,expected[i]));assert err<1e-7,err;max_err=max(max_err,err);all_words+=T
    src_at=0;out_at=0;copy_verified=endpoint_verified=0
    for s,g in zip(spans,m['spans']):
        S=s['source_frames'];n=s['target_frames']
        if s['mode']=='copy':
            for a,v in zip(actual,source):assert fwords(a[out_at:out_at+n])==fwords(x/SCALE for x in v[src_at:src_at+S]);copy_verified+=n
        else:
            h=partition(n);a0=h[0];a1=h[-1]
            for a,v in zip(actual,source):
                assert fwords(a[out_at:out_at+a0])==fwords(x/SCALE for x in v[src_at:src_at+a0]);assert fwords(a[out_at+n-a1:out_at+n])==fwords(x/SCALE for x in v[src_at+S-a1:src_at+S]);endpoint_verified+=a0+a1
        src_at+=S;out_at+=n
    assert copy_verified==summary['protected_exact_words'] and endpoint_verified==summary['elastic_endpoint_exact_words']
    assert c('get_project')==state and src.read_bytes()==initial
    summary.update(verified_payload_bytes=all_words*4,verified_sample_words=all_words,exact_independent_pcm_words=exact,max_independent_pcm_error=max_err,
       source_frames=len(signal),target_frames=T,manifest_sha256=r['manifest_sha256'])
    if not single:
        phase=max(abs(a/2+b)for a,b in zip(*actual));assert phase==0.;summary['shared_mic_phase_max_error']=phase
        at=0;pit=[]
        for s in spans:
            n=s['target_frames'];
            if s['mode']=='elastic':
                ideal=[v/SCALE for v in periodic(n)];v=actual[0][at:at+n];err=max(abs(u-w)for u,w in zip(v,ideal));assert err<2e-6,err
                center=v[HOP:-HOP];f=[abs(sum(complex(math.cos(-math.tau*hz*i/RATE),math.sin(-math.tau*hz*i/RATE))*u for i,u in enumerate(center)))for hz in range(110,131)]
                best=110+max(range(len(f)),key=f.__getitem__);assert best==120,best
                pit.append(dict(actual_fundamental_hz=best,actual_periodic_waveform_error=err,source_frames=s['source_frames'],target_frames=n))
            at+=n
        summary['pitch_proof']=pit
    if single:
        # Independent normalized time-domain pitch estimate of each actual
        # voiced span's interior, measured on the actual native output.
        # This is a waveform diagnostic, not semantic alignment or an ASE
        # quality claim. No estimate affects the native map or output.
        import numpy as np
        def local_pitch(v):
            a=np.asarray(v,dtype=np.float64);est=[]
            for f in (.30,.50,.70):
                mid=round(len(a)*f);win=a[max(0,mid-720):min(len(a),mid+720)];win=win-np.mean(win)
                scores=[]
                for lag in range(160,min(601,len(win)//2)):
                    x=win[:-lag];y=win[lag:];den=np.linalg.norm(x)*np.linalg.norm(y)
                    scores.append((float(np.dot(x,y)/den)if den else 0.,lag))
                peak=max(scores);est.append(RATE/peak[1])
            return dict(local_estimates_hz=est,median_hz=float(np.median(est)))
        origin=0;target=0;views=[]
        for s in spans:
            S=s['source_frames'];n=s['target_frames']
            if s['mode']=='elastic':
                x=[v/SCALE for v in source[0][origin:origin+S]];y=actual[0][target:target+n]
                a,b=local_pitch(x),local_pitch(y);views.append(dict(source_start=origin,target_start=target,source_frames=S,target_frames=n,source_pitch=a,actual_pitch=b))
            origin+=S;target+=n
        summary['speech_pitch_diagnostic']=views
    # Actual waveform envelope and exact protected anchors for display. All
    # original and output samples participate, no fabricated trace.
    def envelope(a):
        hop=max(1,(len(a)+999)//1000)
        return dict(hop=hop,peaks=[max(map(abs,a[i:i+hop]))for i in range(0,len(a),hop)])
    summary['preview']=dict(original=envelope([v/SCALE for v in source[0]]),actual=envelope(actual[0]))
    return summary,src,req

def licensed_voice(d):
    src=Path(os.environ['KIMO_ELASTIC_SPEECH_WAV']).resolve(strict=True);b=src.read_bytes();assert sha(b)==VOICE_SHA
    (d/'original-cc0-reported-speech.wav').write_bytes(b)
    with wave_std.open(io.BytesIO(b))as w:
        assert (w.getframerate(),w.getnchannels(),w.getsampwidth())==(48000,1,2);nframes=w.getnframes();raw=w.readframes(nframes)
    # The pinned original outer RIFF claims an extent four bytes shorter
    # than its actual complete physical data chunk. Python's strict outer
    # bound truncates two words; direct chunk extent and independent FFmpeg
    # agree on the complete physical PCM. Re-author canonical native BWF
    # from exactly those real physical words, no padding or invented data.
    outer=struct.unpack_from('<I',b,4)[0]+8
    assert b[36:40]==b'data' and outer==len(b)-4 and nframes==75648 and len(raw)==151292
    data_bytes=struct.unpack_from('<I',b,40)[0];assert data_bytes==nframes*2 and len(b[44:])==data_bytes
    physical=b[44:];assert physical[:len(raw)]==raw
    decoded=subprocess.check_output(['ffmpeg','-v','error','-i',str(src),'-map','0:a:0','-c:a','pcm_s16le','-f','s16le','-'])
    assert decoded==physical;raw=physical
    # Original public-domain pronunciation PCM16 words lifted exactly to
    # native PCM24, no SRC and no inferred transcription or voice identity.
    values=[v[0]*256 for v in struct.iter_unpack('<h',raw)]
    # Explicit reviewed voiced windows selected from actual original
    # speech (source indices relative to the whole captured utterance).
    # Independently rehearsed stable voiced windows; remaining utterance protected.
    voice_spans=[dict(mode='copy',source_frames=23040,target_frames=23040),dict(mode='elastic',source_frames=3840,target_frames=4200),
      dict(mode='copy',source_frames=47040-26880,target_frames=47040-26880),dict(mode='elastic',source_frames=4800,target_frames=4320),
      dict(mode='copy',source_frames=len(values)-51840,target_frames=len(values)-51840)]
    assert sum(s['source_frames']for s in voice_spans)==len(values)
    return voice_spans,values,dict(source_url=VOICE_URL,source_page=VOICE_PAGE,source_sha256=VOICE_SHA,license='CC0 1.0',creator='Vealhurl / Lingua Libre',native_source_rate=48000,native_source_pcm16_frames=len(values),original_data_declared_frames=nframes,original_outer_riff_end=outer,original_actual_file_bytes=len(b),strict_outer_riff_truncated_words=2,actual_physical_pcm16_ffmpeg_exact=True,no_inferred_or_padded_words=True,source_is_actual_speech=True,source_pcm16_to_pcm24_exact=True,no_automatic_lip_sync=True)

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
                dest.mkdir();(dest/'sentinel').write_bytes(b'prior performance')
            else:
                b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
            fired.set()
        t=threading.Thread(target=react,daemon=True);t.start();err=None
        try:c(TOOL,**(req|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        t.join(31);assert fired.is_set()and err,err
        if competing:assert ('exist'in err.lower()or'publish'in err.lower())and(dest/'sentinel').read_bytes()==b'prior performance'and len(list(dest.iterdir()))==1,err
        else:assert 'reviewed elastic conform source changed'in err and not dest.exists(),err
        assert not list(d.glob('.kimo-recorder-channels-*'));return True
    finally:
        os.close(fd)
        if not competing:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))

def late_stage_race(c,d,req,kind):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    dest=d/('late-stage-'+kind);fired=threading.Event();errors=[]
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d),0x100)>=0
        def react():
            try:
                assert select.select([fd],[],[],40)[0];assert b'.kimo-recorder-channels-' in os.read(fd,8192)
                stages=list(d.glob('.kimo-recorder-channels-*'));assert len(stages)==1;stage=stages[0]
                assert lib.inotify_add_watch(fd,os.fsencode(stage),0x8)>=0;deadline=time.monotonic()+40
                while time.monotonic()<deadline:
                    if not select.select([fd],[],[],max(0,deadline-time.monotonic()))[0]:break
                    if b'manifest.json' not in os.read(fd,8192):continue
                    if kind=='extra':(stage/'late-unreviewed-member').write_bytes(b'not in reviewed manifest')
                    else:
                        paths=sorted(p for p in stage.glob('*.wav')if p.name!='reviewed-performance-source.wav');assert len(paths)==2;p=paths[0];st=p.stat()
                        with p.open('r+b')as f:f.seek(-1,2);b=f.read(1);f.seek(-1,2);f.write(bytes([b[0]^1]))
                        os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
                    fired.set();return
                raise AssertionError('did not observe completed native manifest write')
            except BaseException as e:errors.append(str(e))
        t=threading.Thread(target=react,daemon=True);t.start();err=None
        try:c(TOOL,**(req|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        t.join(41);assert not errors and fired.is_set()and err,(errors,err)
        assert 'reviewed sound stage' in err and ('unexpected member' in err if kind=='extra' else 'final output' in err),err
        assert not dest.exists()and not list(d.glob('.kimo-recorder-channels-*'));return True
    finally:os.close(fd)

def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25);state=c('get_project');nd=d/'technical';nd.mkdir();spans,signal=plan_synthetic();external=os.environ.get('KIMO_VERIFY_ELASTIC_REFERENCE')=='1'
    tech,src,req=check_case(c,nd,spans,signal,external);refusals=0
    def reject(a,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**a),phrase);assert not Path(a['dest_dir']).exists()and not list(nd.glob('.kimo-recorder-channels-*'))and c('get_project')==state;refusals+=1
    reject(req|dict(expected_sha256='0'*64),'full SHA256')
    reject(req|dict(microphones=[MIC1,MIC1]),'distinct reviewed physical')
    reject(req|dict(microphones=[MIC1,dict(interleave_index=3,recorder_channel_index=8)]),'actual physical iXML')
    def change(i,**kw):
        a=copy.deepcopy(req['spans']);a[i].update(kw);return a
    reject(req|dict(spans=change(0,target_frames=402)),'protected copy islands')
    reject(req|dict(spans=change(1,target_frames=960)),'variable spans')
    reject(req|dict(spans=change(1,target_frames=11000)),'variable spans')
    reject(req|dict(target_bwf_time_reference=str(48000*86400-2)),'crosses supported day')
    for variant,phrase in [('transient','unprotected isolated hard transient'),('discordant','coherent shared microphone overlap'),('dc-discordant','coherent shared microphone overlap'),('short','actual native source span invalid'),('rate','48 kHz')]:
        p,a,_,_=author(nd,spans,signal,variant);reject(a,phrase)
    raw=src.read_bytes();st=src.stat();b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(req,'full SHA256')
    finally:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    old=nd/'conformed';prior={p.name:sha(p.read_bytes())for p in old.iterdir()};refused(lambda:c(TOOL,**(req|dict(dest_dir=str(old)))),'already exists');refusals+=1;assert prior=={p.name:sha(p.read_bytes())for p in old.iterdir()}
    cases={'technical':tech};provenance=None
    if external:
        voice=d/'licensed-speech';voice.mkdir();vs,signal,provenance=licensed_voice(voice);sp,_,_=check_case(c,voice,vs,signal,True,True);cases['licensed-speech']=sp
    late=comp=late_child=late_extra=False
    if os.environ.get('KIMO_VERIFY_ELASTIC_RACE')=='1':
        late=race(c,nd,src,req,False);refusals+=1;comp=race(c,nd,src,req,True);refusals+=1;assert c('get_project')==state
        long=d/'late-stage-races';long.mkdir();ss,xx=plan_synthetic();ss[-1]['source_frames']+=192000;ss[-1]['target_frames']+=192000;xx += [0]*192000;_,long_req,_,_=author(long,ss,xx,rf64=False)
        late_child=late_stage_race(c,long,long_req,'child');late_extra=late_stage_race(c,long,long_req,'extra');refusals+=2;assert c('get_project')==state
    rows=list(cases.values());result=dict(cases=cases,licensed_source_provenance=provenance,verified_payload_bytes=sum(x['verified_payload_bytes']for x in rows),verified_sample_words=sum(x['verified_sample_words']for x in rows),exact_independent_pcm_words=sum(x['exact_independent_pcm_words']for x in rows),max_independent_pcm_error=max(x['max_independent_pcm_error']for x in rows),protected_exact_words=sum(x['protected_exact_words']for x in rows),elastic_endpoint_exact_words=sum(x['elastic_endpoint_exact_words']for x in rows),max_independent_overlap_error=max(x['max_independent_overlap_error']for x in rows),full_independent_path_replays=sum(x['full_independent_path_replays']for x in rows),exact_independent_path_count=sum(x['exact_independent_path_count']for x in rows),refusals=refusals,late_source_race=late,competing_destination_preserved=comp,late_stage_child_refused=late_child,late_stage_extra_refused=late_extra,technical_or_licensed_speech_only=True)
    print(json.dumps({k:v for k,v in result.items()if k not in ('cases','licensed_source_provenance')}));return result

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',str(ROOT/'target'/'release'/('kimo-mcp.exe'if os.name=='nt'else'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-elastic-perf-')as t,Kimo(str(exe),timeout=300)as k:proof(k,Path(t))

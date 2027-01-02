"""Actual reviewed production recorder declipping, full native FLOAT32 words,
independently authored PCM24 BWF/iXML and optional SciPy bounded LS oracle.
Original nonmusical engineering bursts/chirps only; clean reference never
provided to Kimo. No source separation or recovered-original identity claim.
"""
import copy
import ctypes
import json
import math
import os
from pathlib import Path
import select
import struct
import subprocess
import tempfile
import threading

from production_bwf_stdio import Kimo, ROOT, refused, wave, track_xml, bext, chunk, sha
from native_sound_bed_reel_stdio import container_chunks
from mcp_client import KimoError

TOOL='restore_verified_native_hard_clipping'
SCALE=8388608
START=37
PHYSICAL=(3,1,4) # deliberately not file order; actual recorder ids 9,2,6
RECORDER={1:2,2:4,3:9,4:6}
RAILS={1:(8000000,-7800000),3:(6000000,-5500000)}
CAP=1.5

def words(a):
    return b''.join(int(v).to_bytes(3,'little',signed=True)for v in a)

def fwords(a):
    return b''.join(struct.pack('<f',v)for v in a)

def float32(v):
    return struct.unpack('<f',struct.pack('<f',v))[0]

def fixture(d,rate,rf64):
    n=rate//4+173
    clean=[[round(SCALE*.045*math.sin(2*math.pi*(319+57*j)*i/rate)) for i in range(n)]for j in range(4)]
    # Multiple independent analytically defined peaks, some over unity,
    # with both signs and asymmetric actual PCM rail codes. Exact source
    # context follows the same parabola around each flattened peak.
    for ch in (1,3):
        p,m=RAILS[ch];a=clean[ch-1]
        for j in range(12):
            center=START+800+(j*701)*(rate//48000)+(ch-1)*90
            sign=1 if j%2==0 else -1
            limit=p if sign>0 else -m
            peak=limit+(2200000 if ch==1 else 900000)+j*20000
            if j==10 and ch==1:peak=13500000 # independently active cap
            curv=(18000+j*700)//(rate//48000)**2
            radius=math.ceil(math.sqrt((peak-limit)/curv))+7
            for i in range(-radius,radius+1):a[center+i]=sign*(peak-curv*i*i)
        # Two same-sign plateaux separated by one truly reliable sample:
        # D² stencils couple these, unlike independent per-run repairs.
        at=START+9400*(rate//48000)
        pattern=[p-1500000,p-500000,p+400000,p+1100000,p+400000,p-400000,p+300000,p+700000,p-400000,p-1200000]
        a[at:at+len(pattern)]=pattern
    # A short independent nonmusical inharmonic chirp/tooth-like sound.
    # Its known unclipped waveform is not a polynomial model.
    a=clean[2];begin=START+9800*(rate//48000);length=1200*(rate//48000)
    for i in range(length):
        t=i/rate;phase=2*math.pi*(420*t+0.5*970*t*t/(length/rate))
        envelope=math.sin(math.pi*(i+.5)/length)**2
        a[begin+i]=round(SCALE*envelope*(.88*math.sin(phase)+.11*math.sin(2.73*phase+.55)))
    source=[x.copy()for x in clean];runs={}
    end=n-43
    for ch,(p,m)in RAILS.items():
        x=source[ch-1];x[:]=[max(m,min(p,v))for v in x]
        candidates=[];i=START+2
        while i<end-2:
            if x[i] not in (p,m):i+=1;continue
            code=x[i];j=i+1
            while j<end and x[j]==code:j+=1
            candidates.append(dict(start_sample=i,sample_frames=j-i,polarity='positive'if code==p else'negative'));i=j
        # Do not assert unknown isolated rail observations are clipped.
        # Omit any coupled region containing a singleton (input remains
        # intact and no complete-original claim is made).
        groups=group_runs(candidates)
        admitted=[]
        for g in groups:
            if all(2<=r['sample_frames']<=256 for r in g) and sum(r['sample_frames']for r in g)<=256:
                lo=g[0]['start_sample'];hi=g[-1]['start_sample']+g[-1]['sample_frames']
                if lo>=START+2 and hi<=end-2:
                    admitted.extend(g)
        assert admitted and all(any(r['polarity']==s for r in admitted)for s in ('positive','negative'))
        runs[ch]=admitted
    ref=(1<<32)-6 if rate==96000 else 540000003
    raw=words(v for i in range(n)for column in source for v in [column[i]])
    src=d/('recorder-rf64.wav'if rf64 else'recorder-riff.wav')
    src.write_bytes(wave(raw,reference=ref,ixml=track_xml(ref,rate=rate),rate=rate,rf64=rf64))
    channels=[]
    for ch in PHYSICAL:
        c=dict(interleave_index=ch,recorder_channel_index=RECORDER[ch],runs=runs.get(ch,[]))
        if ch in RAILS:c.update(positive_rail_code=RAILS[ch][0],negative_rail_code=RAILS[ch][1])
        channels.append(c)
    request=dict(source_path=str(src),expected_sha256=sha(src.read_bytes()),dest_dir=str(d/'never'),
                 start_sample=START,sample_frames=end-START,channels=channels,max_reconstructed_abs=CAP)
    # Retain independent clean reference separately; engine receives only
    # the actually hard-clipped PCM24 BWF and reviewed rail/run contract.
    for ch in PHYSICAL:
        (d/f'heldout-clean-mic{ch}.f32le').write_bytes(fwords(v/SCALE for v in clean[ch-1][START:end]))
    return src,source,clean,ref,request

def group_runs(runs):
    out=[]
    for r in runs:
        if out and r['start_sample']-(out[-1][-1]['start_sample']+out[-1][-1]['sample_frames'])<2:out[-1].append(r)
        else:out.append([r])
    return out

def independent(source,channel,external):
    """Full expected independent signal via SciPy bounded-variable least
    squares on explicit D² rows (dense, no native banded implementation)."""
    output=[float32(v/SCALE)for v in source]
    details=[];mask=set()
    if not channel['runs']:return output,details,mask
    pos,neg=channel['positive_rail_code']/SCALE,channel['negative_rail_code']/SCALE
    for runs in group_runs(channel['runs']):
        indices=[i-START for r in runs for i in range(r['start_sample'],r['start_sample']+r['sample_frames'])]
        assert all(i not in mask for i in indices);mask.update(indices)
        a,b=indices[0]-2,indices[-1]+3
        before=[v/SCALE for v in source[a:b]]
        before_curv=math.fsum((x-2*y+z)**2 for x,y,z in zip(before,before[1:],before[2:]))
        detail=dict(start_sample=a+START+2,end_sample_exclusive=b+START-2,unknown_samples=len(indices),before=before_curv)
        if external:
            import numpy as np
            from scipy.optimize import lsq_linear
            n=b-a;D=np.zeros((n-2,n))
            for j in range(n-2):D[j,j:j+3]=[1.,-2.,1.]
            idx=np.array(indices)-a;known=np.array(before);known[idx]=0
            M=D[:,idx];target=-D@known
            low=np.array([pos if source[i]>0 else -CAP for i in indices])
            high=np.array([CAP if source[i]>0 else neg for i in indices])
            q=lsq_linear(M,target,bounds=(low,high),method='bvls',tol=1e-13,max_iter=4096)
            assert q.success and q.optimality<1e-9,(q.status,q.optimality)
            for i,v in zip(indices,q.x):output[i]=float32(float(v))
            detail.update(after=float(2*q.cost),kkt=float(q.optimality),active=int(np.count_nonzero(q.active_mask)))
        details.append(detail)
    return output,details,mask

def native_case(c,d,rate,rf64,external):
    src,source,clean,ref,base=fixture(d,rate,rf64)
    saved=src.read_bytes();before=c('get_project')
    dest=d/'restored'
    result=c(TOOL,**(base|dict(dest_dir=str(dest))))
    manifest=json.loads((dest/'manifest.json').read_bytes())
    assert sha((dest/'manifest.json').read_bytes())==result['manifest_sha256']
    assert result['actual_words_verified'] and result['source_unchanged'] and not result['project_changed'] and not result['original_signal_identity_claimed']
    assert manifest['schema']=='kimo.native-production-hard-clip-restoration.1'
    assert manifest['source']['file_sha256']==sha(saved) and manifest['source']['bwf']['umid_hex'] is not None
    assert manifest['source']['sample_rate']==rate and manifest['source']['container']==('RF64'if rf64 else'WAVE')
    assert manifest['source']['ixml']['tracks'][2]['channel_index']==9
    assert not manifest['derived_ixml_written'] and manifest['derived_umid_and_loudness_cleared']
    assert manifest['outputs']==result['outputs']
    count=base['sample_frames'];end=START+count
    expected_interleaved=words(v for i in range(START,end)for column in source for v in [column[i]])
    assert manifest['source_selected_interleaved_pcm24_sha256']==sha(expected_interleaved)
    total_bytes=exact_unedited=patched=exact_patched=over=0
    maxerr=maxkkt=maxrounded=0.;snrs=[];active=0;coupled=0;preview=None
    for row,channel in zip(result['outputs'],base['channels']):
        ch=channel['interleave_index'];assert row['selection']==channel|dict(positive_rail_code=channel.get('positive_rail_code'),negative_rail_code=channel.get('negative_rail_code'))
        assert row['source_declared_track']['channel_index']==RECORDER[ch] and row['source_declared_track']['interleave_index']==ch
        p=dest/row['file'];raw=p.read_bytes();chunks,at,ds=container_chunks(raw);assert ds is None
        assert set(chunks)=={b'fmt ',b'bext',b'fact',b'data'}
        assert struct.unpack('<HHIIHHH',chunks[b'fmt '])==(3,1,rate,rate*4,4,32,0)
        assert struct.unpack('<I',chunks[b'fact'])==(count,)
        assert struct.unpack_from('<QH',chunks[b'bext'],338)==(ref+START,2)
        assert chunks[b'bext'][288:320]==bytes(32) and chunks[b'bext'][348:412]==bytes(64)
        assert struct.unpack_from('<5H',chunks[b'bext'],412)==(0x7fff,)*5
        assert chunks[b'bext'][256:288]==bext(ref,rate)[256:288] and chunks[b'bext'][320:338]==bext(ref,rate)[320:338]
        assert b'IEEE FLOAT32 hard-clip reconstruction' in chunks[b'bext'][602:]
        assert row['data_sha256']==sha(chunks[b'data']) and row['file_sha256']==sha(raw) and row['header_sha256']==sha(raw[:at])
        assert row['file_bytes']==len(raw) and row['data_bytes']==count*4
        ff=subprocess.check_output(['ffmpeg','-v','error','-xerror','-i',str(p),'-map','0:a:0','-c:a','pcm_f32le','-f','f32le','-'])
        assert ff==chunks[b'data'] and len(ff)==count*4
        actual=[v[0]for v in struct.iter_unpack('<f',ff)]
        supplied=source[ch-1][START:end];hidden=clean[ch-1][START:end]
        assert row['source_physical_pcm24_sha256']==sha(words(supplied))
        want,details,mask=independent(supplied,channel,external)
        assert len(row['groups'])==len(details)
        for g,q,authored in zip(row['groups'],details,group_runs(channel['runs'])):
            assert (g['start_sample'],g['end_sample_exclusive'],g['unknown_samples'])==(q['start_sample'],q['end_sample_exclusive'],q['unknown_samples'])
            assert g['kkt_max_abs']<=1e-8 and abs(g['curvature_before']-q['before'])<1e-10
            assert g['curvature_after']<=g['curvature_before']+1e-12
            if external:
                assert abs(g['curvature_after']-q['after'])<1e-10,(g,q)
                active+=q['active']
            # Independently audit the actual published float32 (not
            # merely the pre-quantization optimizer). Five-point D^T D
            # stencil and direct squared curvature of complete support.
            i0=g['start_sample']-START;i1=g['end_sample_exclusive']-START
            values=actual[i0-2:i1+2]
            actual_curvature=math.fsum((a-2*b+c)**2 for a,b,c in zip(values,values[1:],values[2:]))
            assert abs(g['curvature_after_float32']-actual_curvature)<1e-11
            projected=[]
            for run in authored:
                for i in range(run['start_sample']-START,run['start_sample']-START+run['sample_frames']):
                    v=actual[i];derivative=6*v-4*(actual[i-1]+actual[i+1])+actual[i-2]+actual[i+2]
                    lo,hi=((channel['positive_rail_code']/SCALE,CAP) if run['polarity']=='positive' else (-CAP,channel['negative_rail_code']/SCALE))
                    projected.append(abs(min(0.,derivative)if v==lo else max(0.,derivative)if v==hi else derivative))
            rounded=max(projected)
            assert abs(rounded-g['rounded_kkt_max_abs'])<1e-11 and rounded<=1e-8+16*CAP*2**-24
            maxkkt=max(maxkkt,g['kkt_max_abs']);maxrounded=max(maxrounded,rounded)
        coupled+=sum(len(g)>1 for g in group_runs(channel['runs']))
        assert row['reviewed_clipped_samples']==len(mask) and row['non_admitted_words_exact']==count-len(mask)
        for i,v in enumerate(actual):
            b=ff[i*4:i*4+4]
            if i not in mask:
                assert b==struct.pack('<f',supplied[i]/SCALE),(ch,i)
                exact_unedited+=1
            else:
                assert -CAP<=v<=CAP
                if supplied[i]>0:assert v>=channel['positive_rail_code']/SCALE
                else:assert v<=channel['negative_rail_code']/SCALE
                if external:
                    err=abs(v-want[i]);maxerr=max(maxerr,err)
                    assert err<=2.5e-7,(ch,i,v,want[i],err)
                    exact_patched+=int(b==struct.pack('<f',want[i]))
                patched+=1
            over+=abs(v)>1.
        actual_changed=sum(actual[i]!=float32(supplied[i]/SCALE)for i in mask)
        assert row['reconstructed_samples']==actual_changed
        assert row['actual_sample_peak_linear']==max(map(abs,actual))
        if mask:
            e0=math.fsum(((supplied[i]-hidden[i])/SCALE)**2 for i in range(count))
            e1=math.fsum((v-hidden[i]/SCALE)**2 for i,v in enumerate(actual))
            improvement=10*math.log10(e0/e1)
            assert improvement>5.,(rate,ch,improvement)
            snrs.append(dict(physical=ch,heldout_sdr_gain_db=improvement,samples=len(mask),changed=actual_changed))
        if ch==1:
            r=channel['runs'][0];lo=r['start_sample']-START-8;hi=lo+r['sample_frames']+16
            preview=dict(start_sample=START+lo,source=[v/SCALE for v in supplied[lo:hi]],clean=[v/SCALE for v in hidden[lo:hi]],restored=actual[lo:hi])
        total_bytes+=len(ff)
    assert coupled>=2 and patched>0 and over>0 and c('get_project')==before and src.read_bytes()==saved
    if external:assert active>0
    return dict(payload_bytes=total_bytes,exact_unedited_words=exact_unedited,reviewed_clipped_samples=patched,
                independent_exact_reconstructed_words=exact_patched,max_independent_linear_error=maxerr,
                max_kkt=maxkkt,max_rounded_kkt=maxrounded,heldout_gains=snrs,over_unity_words=over,coupled_groups=coupled,
                independent_active_bounds=active,preview=preview,manifest_sha256=result['manifest_sha256']),src,base

def race(c,d,src,base,competing):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    original=src.read_bytes();st=src.stat();dest=d/('competing'if competing else'late-source')
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d if competing else src),0x100 if competing else 0x10)>=0
        fired=threading.Event()
        def react():
            if not select.select([fd],[],[],30)[0]:return
            e=os.read(fd,4096)
            if competing:
                if b'.kimo-recorder-channels-'not in e:return
                dest.mkdir();(dest/'sentinel').write_bytes(b'prior publication')
            else:
                # Source copy has already closed. The verified snapshot is
                # used for reconstruction; actual late live source must fail.
                raw=bytearray(original);raw[-1]^=1
                src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
            fired.set()
        t=threading.Thread(target=react,daemon=True);t.start();err=None
        try:c(TOOL,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        t.join(31)
        assert fired.is_set() and err,err
        if competing:
            assert 'exist'in err.lower()or'publish'in err.lower(),err
            assert (dest/'sentinel').read_bytes()==b'prior publication' and len(list(dest.iterdir()))==1
        else:assert 'reviewed declipping source changed'in err and not dest.exists(),err
        assert not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:
        os.close(fd)
        if not competing:src.write_bytes(original);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))

def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25);state=c('get_project')
    external=os.environ.get('KIMO_VERIFY_DECLIPPING_REFERENCE')=='1'
    cases={};inputs={}
    for rate,rf64 in ((48000,False),(96000,True)):
        q=d/str(rate);q.mkdir();cases[str(rate)],src,base=native_case(c,q,rate,rf64,external)
        inputs[rate]=(q,src,base)
    q,src,base=inputs[48000];no=Path(base['dest_dir']);raw=src.read_bytes();refusals=0
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**args),phrase)
        assert not no.exists() and not list(q.glob('.kimo-recorder-channels-*')) and c('get_project')==state
        refusals+=1
    def mutate(fn):
        a=copy.deepcopy(base);fn(a);return a
    reject(base|dict(expected_sha256='0'*64),'full SHA256')
    reject(mutate(lambda a:a['channels'][0].update(recorder_channel_index=5)),'actual physical iXML')
    reject(mutate(lambda a:a['channels'][0].pop('positive_rail_code')),'both reviewed signed')
    reject(mutate(lambda a:a['channels'][0].update(positive_rail_code=6000001)),'actual exact constant')
    reject(mutate(lambda a:a['channels'][0]['runs'][0].update(sample_frames=1)),'plateaux')
    a=copy.deepcopy(base);r=a['channels'][0]['runs'][0];r['start_sample']+=1;r['sample_frames']-=1
    reject(a,'context')
    reject(mutate(lambda a:a['channels'][0]['runs'].insert(0,copy.deepcopy(a['channels'][0]['runs'][0]))),'plateaux')
    reject(base|dict(max_reconstructed_abs=.5),'below explicit reconstruction ceiling')
    reject(base|dict(max_output_mib=1),'aggregate sample or output budget')
    # Independently authored foreign source metadata with no actual map or
    # an unsupported opaque chunk, not an unverified hash-only mutation.
    other=q/'no-map.wav';original_pcm=container_chunks(raw)[0][b'data']
    other.write_bytes(wave(original_pcm,reference=123,ixml=None,rate=48000,rf64=False))
    reject(base|dict(source_path=str(other),expected_sha256=sha(other.read_bytes())),'actual reviewed iXML')
    other.unlink()
    opaque=q/'opaque.wav';opaque.write_bytes(wave(original_pcm,reference=123,ixml=track_xml(123,rate=48000),rate=48000,rf64=False,extra=chunk(b'cue ',b'six!')))
    reject(base|dict(source_path=str(opaque),expected_sha256=sha(opaque.read_bytes())),'opaque source chunks');opaque.unlink()
    # Actual two complete adjacent plateaux share one reliable sample;
    # each fits the per-run cap but their D²-coupled group is too large.
    large=q/'oversized-coupled.wav';payload=bytearray(original_pcm);at=START+10;p=6000000
    for i in range(at,at+261):
        payload[i*12+6:i*12+9]=(0 if i==at+130 else p).to_bytes(3,'little',signed=True)
    # Exact reliable stencil context at the group edges.
    for i in (at-2,at-1,at+261,at+262):payload[i*12+6:i*12+9]=bytes(3)
    large.write_bytes(wave(payload,reference=123,ixml=track_xml(123,rate=48000),rate=48000,rf64=False))
    opts=dict(interleave_index=3,recorder_channel_index=9,positive_rail_code=p,negative_rail_code=-5500000,
              runs=[dict(start_sample=at,sample_frames=130,polarity='positive'),dict(start_sample=at+131,sample_frames=130,polarity='positive')])
    reject(base|dict(source_path=str(large),expected_sha256=sha(large.read_bytes()),channels=[opts]),'coupled group unknown sample budget')
    large.unlink()
    # Same-length, same-mtime unsafe source substitution.
    st=src.stat();bad=bytearray(raw);bad[-1]^=1;src.write_bytes(bad);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base,'full SHA256')
    finally:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    existing=q/'restored';old={p.name:sha(p.read_bytes())for p in existing.iterdir()}
    refused(lambda:c(TOOL,**(base|dict(dest_dir=str(existing)))),'already exists');refusals+=1
    assert old=={p.name:sha(p.read_bytes())for p in existing.iterdir()}
    late=comp=False
    if os.environ.get('KIMO_VERIFY_DECLIPPING_RACE')=='1':
        q,src,base=inputs[96000] # larger source and more reconstruction work
        late=race(c,q,src,base,False);refusals+=1
        comp=race(c,q,src,base,True);refusals+=1
    assert c('get_project')==state
    metrics=dict(cases=cases,verified_payload_bytes=sum(v['payload_bytes']for v in cases.values()),
                 exact_non_admitted_words=sum(v['exact_unedited_words']for v in cases.values()),
                 reviewed_clipped_samples=sum(v['reviewed_clipped_samples']for v in cases.values()),
                 independent_exact_reconstructed_words=sum(v['independent_exact_reconstructed_words']for v in cases.values()),
                 max_independent_linear_error=max(v['max_independent_linear_error']for v in cases.values()),
                 max_kkt=max(v['max_kkt']for v in cases.values()),max_rounded_kkt=max(v['max_rounded_kkt']for v in cases.values()),over_unity_words=sum(v['over_unity_words']for v in cases.values()),
                 refusals=refusals,independent_scipy_oracle=external,late_source_rehash_race=late,competing_destination_preserved=comp,
                 technical_fixture=True)
    print(json.dumps({k:v for k,v in metrics.items()if k!='cases'}));return metrics

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-hard-clipping-')as td,Kimo(str(exe),timeout=300)as k:proof(k,Path(td))

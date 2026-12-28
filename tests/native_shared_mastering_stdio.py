"""Actual shared localization mastering. Original technical tones/impulses
only, never a music soundtrack. Independent signed PCM24 words, complete
gated-energy oracle and optional system libebur128 + scipy references.
"""
import copy
import ctypes
import json
import math
import os
from pathlib import Path
import select
import shutil
import struct
import subprocess
import tempfile
import threading

from native_sound_bed_reel_stdio import (
    Kimo, ROOT, LAYOUTS, SR, ZERO, mono, clip, route, cue_ref,
    container_chunks, sha, digest, refused, almost,
)
from native_sound_bed_qc_stdio import PHASE
from mcp_client import KimoError

BED='export_native_sound_bed_package'
REEL='assemble_verified_native_sound_bed_reel'
LOCAL='assemble_verified_native_sound_localization'
MASTER='master_verified_native_localization'
START=2000
TOTAL=192000
COUNTS=(96000,96000)
WEIGHTS=((1.,1.),(1.,1.,1.,0.,1.41,1.41),(1.,1.,1.,0.,1.,1.,1.41,1.41))
# Official libebur128 channel labels: M±030, M±000, UNUSED LFE,
# M±110 for 5.1, M±135 back and M±090 side for 7.1 Annex 3.
EBU_CHANNELS=((1,2),(1,2,3,0,4,5),(1,2,3,0,13,14,11,12))
SPEAKER_GAINS=(
    ((.9,.7),(.9,.7,.1,0,.4,-.3),(.9,.7,.1,0,.2,-.2,.4,-.3)),
    ((.3,-.8),(.3,-.8,.2,0,-.2,.4),(.3,-.8,.2,0,-.1,.15,-.2,.4)),
    ((.8,.6),(.5,.4,1.,0,.1,.15),(.5,.4,1.,0,.1,.05,.1,.15)),
    ((.8,.6),(.5,.4,1.,0,.1,.15),(.5,.4,1.,0,.1,.05,.1,.15)),
)
LFE_PLUS=((0,0),(0,0,0,1,0,0),(0,0,0,1,0,0,0,0))
LFE_MINUS=((0,0),(0,0,0,-1,0,0),(0,0,0,-1,0,0,0,0))
ROLES=('me','original','dub')


def setup(c,d):
    c('new_project',width=64,height=64,fps=25)
    paths=[];tracks=[]
    for i,(amp,freq) in enumerate(((.009,733),(.007,1587),(.016,1027),(.0176,1139))):
        # Active intervals and technical low-level windows: the latter are
        # far below the original absolute gate but enter under common gain.
        vals=[]
        for n in range(TOTAL+128):
            t=(n-64)/SR
            envelope=1. if 0<=t<.8 or 1.8<=t<3.0 else .005
            vals.append(round(8388608*amp*envelope*math.sin(2*math.pi*freq*t)))
        p=d/f'nonmusical-tech-{i}.wav';mono(p,vals,SR);paths.append(p)
        aid=c('import_media',path=str(p))['asset_id'];c('pin_original_media',asset_ids=[aid])
        tracks.append(clip(c,aid,START,TOTAL,64,SR)['track_id'])
    # A pair of same-sign technical impulses produces an intersample peak
    # in the shared M&E LFE. It is exactly cancelled in BOTH language
    # programme versions, so only a genuine all-role peak gate catches it.
    impulse=[0]*(TOTAL+128)
    impulse[64+95999]=impulse[64+96000]=838861
    p=d/'technical-shared-lfe.wav';mono(p,impulse,SR);paths.append(p)
    aid=c('import_media',path=str(p))['asset_id'];c('pin_original_media',asset_ids=[aid])
    lfe=clip(c,aid,START,TOTAL,64,SR)['track_id']
    reels={}
    for i,name in enumerate(('music','effects','dialogue','dub_dialogue')):
        rs=[route(tracks[i],SPEAKER_GAINS[i])]
        if i:rs.append(route(lfe,LFE_PLUS if i==1 else LFE_MINUS))
        refs=[];pos=START
        for j,n in enumerate(COUNTS):
            q=d/f'{name}-cue-{j}'
            c(BED,dest_dir=str(q),record_start_sample=pos,sample_frames=n,record_zero_bwf_time_reference=str(ZERO),
              encoding='float32',routes=rs)
            refs.append(cue_ref(q));pos+=n
        q=d/f'{name}-reel';c(REEL,dest_dir=str(q),cues=refs,container='riff')
        reels[name]=q
    localized=d/'localized-float-rf64'
    r=c(LOCAL,dest_dir=str(localized),container='rf64',**{k:cue_ref(v)for k,v in reels.items()})
    assert r['shared_me_verified']
    for p in d.glob('*-cue-*'):
        if p.is_dir():shutil.rmtree(p)
    for p in paths:p.rename(p.with_suffix('.offline'))
    return localized


def exact_code(v):
    assert -1<=v<=8388607/8388608
    x=v*8388608.
    return math.floor(x+.5) if x>=0 else math.ceil(x-.5)


def expected_pcm(data,gain):
    return b''.join(exact_code(v[0]*gain).to_bytes(3,'little',signed=True)for v in struct.iter_unpack('<f',data))


def source_file(source,role,idx):
    return source/role/(LAYOUTS[idx][0]+'.wav')


def scipy_reference(data,nc,idx,enc):
    """Explicit independent cascaded direct IIR, complete window means,
    exact gate counts, and direct finite convolution (no histogram)."""
    import numpy as np
    from scipy.signal import lfilter
    if enc=='float32':
        x=np.frombuffer(data,dtype='<f4').astype(np.float64).reshape(-1,nc)
    else:
        octets=np.frombuffer(data,dtype=np.uint8).astype(np.int32).reshape(-1,3)
        v=octets[:,0]+(octets[:,1]<<8)+(octets[:,2]<<16)
        v=np.where(v>=8388608,v-16777216,v)
        x=v.astype(np.float64).reshape(-1,nc)/8388608.
    y=lfilter([1.53512485958697,-2.69169618940638,1.19839281085285],[1.,-1.69065929318241,.73248077421585],x,axis=0)
    y=lfilter([1.,-2.,1.],[1.,-1.99004745483398,.99007225036621],y,axis=0)
    e=np.sum(y*y*np.array(WEIGHTS[idx]),axis=1)
    blocks=[float(np.mean(e[j:j+19200])) for j in range(0,len(x)-19200+1,4800)]
    g=measure_blocks(blocks,0.)
    peak=np.max(np.abs(x),axis=0)
    reconstruct=peak.copy()
    for phase in PHASE:
        k=np.array(phase,dtype=np.float64)/8192
        for i in range(nc):
            reconstruct[i]=max(reconstruct[i],np.max(np.abs(np.convolve(x[:,i],k,'full'))))
    return dict(samples=x,blocks=blocks,gated=g,peak=peak,reconstruct=reconstruct)


def measure_blocks(blocks,gain_db):
    p=10**(gain_db/10);a=10**((-70+.691)/10)
    absblock=[x*p for x in blocks if x*p>a]
    if not absblock:return dict(integrated_lufs=None,relative_gate_lufs=None,absolute_gated_blocks=0,relative_gated_blocks=0)
    threshold=math.fsum(absblock)/len(absblock)/10
    rel=[v for v in absblock if v>threshold]
    return dict(integrated_lufs=-.691+10*math.log10(math.fsum(rel)/len(rel)) if rel else None,
                relative_gate_lufs=-.691+10*math.log10(threshold),absolute_gated_blocks=len(absblock),relative_gated_blocks=len(rel))


def libebur(x,idx):
    """Independent mature libebur128 with exact nominal 7.1 labels,
    NOT FFmpeg's historical all-back boost approximation."""
    import numpy as np
    name=os.environ.get('KIMO_EBUR128_LIB','libebur128.so.1')
    lib=ctypes.CDLL(name)
    lib.ebur128_init.argtypes=[ctypes.c_uint,ctypes.c_ulong,ctypes.c_int];lib.ebur128_init.restype=ctypes.c_void_p
    lib.ebur128_set_channel.argtypes=[ctypes.c_void_p,ctypes.c_uint,ctypes.c_int];lib.ebur128_set_channel.restype=ctypes.c_int
    lib.ebur128_add_frames_double.argtypes=[ctypes.c_void_p,ctypes.POINTER(ctypes.c_double),ctypes.c_size_t];lib.ebur128_add_frames_double.restype=ctypes.c_int
    lib.ebur128_loudness_global.argtypes=[ctypes.c_void_p,ctypes.POINTER(ctypes.c_double)];lib.ebur128_loudness_global.restype=ctypes.c_int
    lib.ebur128_destroy.argtypes=[ctypes.POINTER(ctypes.c_void_p)]
    version=[ctypes.c_int() for _ in range(3)]
    lib.ebur128_get_version(*(ctypes.byref(i)for i in version))
    v='.'.join(str(i.value)for i in version)
    assert v=='1.2.6',v
    rows=np.ascontiguousarray(x,dtype=np.float64);s=lib.ebur128_init(rows.shape[1],SR,5);assert s
    state=ctypes.c_void_p(s)
    try:
        for i,channel in enumerate(EBU_CHANNELS[idx]):assert lib.ebur128_set_channel(state,i,channel)==0
        assert lib.ebur128_add_frames_double(state,rows.ctypes.data_as(ctypes.POINTER(ctypes.c_double)),len(rows))==0
        value=ctypes.c_double();assert lib.ebur128_loudness_global(state,ctypes.byref(value))==0
        return value.value if math.isfinite(value.value)else None
    finally:lib.ebur128_destroy(ctypes.byref(state))


def compare_measure(native,ind,idx):
    g=ind['gated']
    assert native['absolute_gated_blocks']==g['absolute_gated_blocks'] and native['relative_gated_blocks']==g['relative_gated_blocks']
    errs=[]
    for key in ('integrated_lufs','relative_gate_lufs'):
        a,b=native[key],g[key]
        if b is None:assert a is None
        else:assert abs(a-b)<1e-6,(key,a,b);errs.append(abs(a-b))
    peakerr=0.
    for j,r in enumerate(native['speakers']):
        assert r['loudness_weight']==WEIGHTS[idx][j]
        assert r['sample_peak_linear']==float(ind['peak'][j])
        peakerr=max(peakerr,abs(r['estimated_true_peak_linear']-float(ind['reconstruct'][j])))
    assert peakerr<2e-11,peakerr
    independent=libebur(ind['samples'],idx)
    if g['integrated_lufs'] is None:assert independent is None;liberror=0.
    else:
        liberror=abs(independent-g['integrated_lufs']);assert liberror<0.015,(idx,independent,g['integrated_lufs'])
    return max(errs,default=0.),peakerr,liberror


def read_sources(source,external):
    found={}
    for i,(_,_,spk,_) in enumerate(LAYOUTS):
        for role in ROLES:
            p=source_file(source,role,i);a=container_chunks(p.read_bytes())[0][b'data']
            if external:found[(i,role)]=scipy_reference(a,len(spk),i,'float32')
    return found



def independent_shared_intervals(refs,idx,decision):
    """Enumerate the common partition of *both* programme absolute-gate
    breakpoints and independently measure the base loudness inside each
    region. Unlike the native sorted retained-set solver, deliberately
    rescan all windows at each midpoint."""
    peak=max(float(max(refs[idx,r]['reconstruct']))for r in ROLES)
    sample=max(float(max(refs[idx,r]['peak']))for r in ROLES)
    l1=max(1.,max(sum(abs(c)for c in p)/8192 for p in PHASE))
    margin=l1/16777216.+1e-12
    upper=min(24.,20*math.log10((10**(decision['max_true_peak_dbtp']/20)-margin)/peak),
                 20*math.log10((8388607/8388608)/sample))
    assert abs(upper-decision['all_role_peak_limited_upper_gain_db'])<1e-7
    lower=-48.
    edges={lower,upper}
    for role in ('original','dub'):
        for e in refs[idx,role]['blocks']:
            if e>0:
                edge=-70-(-.691+10*math.log10(e))
                if lower<edge<upper:edges.add(edge)
    edges=sorted(edges)
    intervals=[]
    for a,b in zip(edges,edges[1:]):
        mid=a+(b-a)*.5
        lo,hi=a,b
        for role in ('original','dub'):
            v=measure_blocks(refs[idx,role]['blocks'],mid)['integrated_lufs']
            if v is None:break
            base=v-mid
            lo=max(lo,decision['target_lufs']-decision['tolerance_lu']-base)
            hi=min(hi,decision['target_lufs']+decision['tolerance_lu']-base)
        else:
            if lo<hi:intervals.append((lo,hi))
    assert intervals
    chosen=decision['chosen_unquantized_interval']
    assert any(abs(lo-chosen['lo'])<1e-6 and abs(hi-chosen['hi'])<1e-6 for lo,hi in intervals),(chosen,intervals)
    assert abs((chosen['hi']-chosen['lo'])-max(hi-lo for lo,hi in intervals))<1e-6
    return len(intervals)


def inspect(dest,result,source,external,source_refs):
    m=json.loads((dest/'manifest.json').read_bytes())
    assert m['schema']=='kimo.native-shared-localization-master.1' and digest(dest/'manifest.json')==result['manifest_sha256']
    assert m['source_localization_manifest_sha256']==digest(source/'manifest.json')
    assert m['layout_decisions']==result['layout_decisions'] and m['versions']==result['versions']
    assert m['all_source_words_verified'] and m['actual_outputs_verified'] and m['common_gain_per_layout']
    assert result['all_source_words_verified'] and result['actual_outputs_verified'] and not result['project_changed'] and not result['loudness_certified']
    assert m['clock']==dict(record_start_sample=START,record_end_exclusive=START+TOTAL,record_zero_bwf_time_reference=ZERO,bwf_time_reference=ZERO+START,sample_frames=TOTAL)
    versions={v['role']:v for v in m['versions']}
    assert list(versions)==list(ROLES)
    basis=[dict(layout=x['layout'],data_sha256=x['data_sha256'])for x in versions['me']['outputs']]
    assert versions['me']['shared_mastered_me_payloads'] is None
    assert versions['original']['shared_mastered_me_payloads']==versions['dub']['shared_mastered_me_payloads']==basis
    verified=0;max_lu=max_peak=max_lib=0.;increased=0;actual_gains=[];result_lufs={};feasible_counts=[]
    for idx,(layout,fflayout,speakers,mask) in enumerate(LAYOUTS):
        decision=result['layout_decisions'][idx]
        assert decision['layout']==layout and decision['common_feasible_interval_count']>=1
        assert all(n>=1 for n in decision['per_program_interval_counts'])
        gain_db=decision['common_gain_db'];gain=decision['common_gain_linear']
        assert abs(gain-10**(gain_db/20))<1e-13
        actual_gains.append(gain_db)
        if external:
            feasible_counts.append(independent_shared_intervals(source_refs,idx,decision))
            # Independently evaluate exact source blocks at chosen gain,
            # including abs-gate membership changed by uniform gain.
            for role in ('original','dub'):
                q=measure_blocks(source_refs[idx,role]['blocks'],gain_db)
                assert abs(q['integrated_lufs']-decision['target_lufs'])<=decision['tolerance_lu']+1e-7
        for role,version in versions.items():
            row=version['outputs'][idx]
            assert row['layout']==layout and row['common_gain_db']==gain_db and row['common_gain_linear']==gain
            assert row['programme_loudness_required']==(role!='me') and row['requested_checks_passed']
            nc=len(speakers);p=dest/role/row['file'];raw=p.read_bytes();chunks,at,ds=container_chunks(raw);data=chunks[b'data']
            kind=m['container'];assert row['container']==kind and row['encoding']=='pcm24'
            assert (ds is not None)==(kind=='RF64')
            if ds:assert ds==(len(raw)-8,len(data),TOTAL,0)
            guid=bytes.fromhex('0100000000001000800000aa00389b71')
            assert struct.unpack('<HHIIHHHHI16s',chunks[b'fmt '])==(0xfffe,nc,SR,SR*nc*3,nc*3,24,22,24,mask,guid)
            assert struct.unpack_from('<QH',chunks[b'bext'],338)==(ZERO+START,0)
            assert b'fact' not in chunks
            assert (row['file_bytes'],row['data_bytes'],row['file_sha256'],row['header_sha256'],row['data_sha256'])==(len(raw),len(data),sha(raw),sha(raw[:at]),sha(data))
            orig=container_chunks(source_file(source,role,idx).read_bytes())[0][b'data']
            assert row['source_data_sha256']==sha(orig)
            expected=expected_pcm(orig,gain)
            ff=subprocess.check_output(['ffmpeg','-v','error','-xerror','-i',str(p),'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-'])
            assert len(data)==TOTAL*nc*3 and data==expected==ff,(role,layout,'actual PCM24 common words')
            assert row['output']['estimated_true_peak_dbtp']<=decision['max_true_peak_dbtp']
            if role!='me':
                assert abs(row['output']['integrated_lufs']-decision['target_lufs'])<=decision['tolerance_lu']
                increased+=int(row['output']['absolute_gated_blocks']>row['input']['absolute_gated_blocks'])
            result_lufs[f'{role}:{layout}']=row['output']['integrated_lufs']
            if external:
                before=source_refs[idx,role];after=scipy_reference(data,nc,idx,'pcm24')
                for native,ind in ((row['input'],before),(row['output'],after)):
                    lu,p,lib=compare_measure(native,ind,idx)
                    max_lu=max(max_lu,lu);max_peak=max(max_peak,p);max_lib=max(max_lib,lib)
            verified+=len(data)
    assert increased>=1,'fixture failed to cross the absolute loudness gate with common gain'
    # Both actual program LFE channels are zero; only M&E carries transient.
    for role in ROLES:
        out=versions[role]['outputs'][2]['output']['speakers'][3]
        assert (out['sample_peak_linear']>0)==(role=='me')
    return dict(verified_payload_bytes=verified,absolute_gate_membership_increases=increased,gains_db=actual_gains,
                native_lufs=result_lufs,max_independent_lu_error=max_lu,max_independent_peak_linear_error=max_peak,
                max_libebur128_lu_difference=max_lib,independent_feasible_interval_counts=feasible_counts)


def transform(source,target,role,idx,fn):
    """Adversarial reviewed actual program payload, not a pretend source
    replay. Rewrite the raw member and its actual content digest."""
    shutil.copytree(source,target)
    path=target/role/(LAYOUTS[idx][0]+'.wav');raw=bytearray(path.read_bytes())
    _,at,_=container_chunks(bytes(raw))
    vals=struct.iter_unpack('<f',raw[at:])
    raw[at:]=b''.join(struct.pack('<f',fn(v[0]))for v in vals);path.write_bytes(raw)
    manifest=target/'manifest.json';m=json.loads(manifest.read_bytes())
    row=next(v for v in m['versions']if v['role']==role)['outputs'][idx]
    row['file_sha256']=sha(raw);row['data_sha256']=sha(raw[at:])
    manifest.write_text(json.dumps(m),'utf8')


def late_race(c,d,base,source):
    p=source/'me'/'stereo.wav';original=p.read_bytes();st=p.stat();bad=bytearray(original);bad[-1]^=1
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    dest=d/'late-source'
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(p),0x10)>=0
        fired=threading.Event()
        def mutate():
            # The exact member is first analyzed, then read during PCM
            # mastering. Wait for both real read handles to close before
            # mutation so the late live source rehash must catch it.
            seen=0
            while seen<2 and select.select([fd],[],[],30)[0]:
                events=os.read(fd,4096)
                at=0
                while at+16<=len(events):
                    wd,mask,cookie,n=struct.unpack_from('iIII',events,at);at+=16+n
                    if mask&0x10:seen+=1
            if seen>=2:
                p.write_bytes(bad);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns));fired.set()
        w=threading.Thread(target=mutate,daemon=True);w.start();err=None
        try:c(MASTER,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        w.join(31)
        assert fired.is_set() and err and 'reviewed shared mastering source changed' in err,err
        assert not dest.exists() and not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:
        os.close(fd);p.write_bytes(original);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))


def competing(c,d,base):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    dest=d/'competing'
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d),0x100)>=0
        fired=threading.Event()
        def mutate():
            if select.select([fd],[],[],30)[0] and b'.kimo-recorder-channels-' in os.read(fd,4096):
                dest.mkdir();(dest/'sentinel').write_bytes(b'prior publication');fired.set()
        w=threading.Thread(target=mutate,daemon=True);w.start();err=None
        try:c(MASTER,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        w.join(31);assert fired.is_set() and err and ('exist' in err.lower() or 'publish' in err.lower()),err
        assert (dest/'sentinel').read_bytes()==b'prior publication' and len(list(dest.iterdir()))==1
        assert not list(d.glob('.kimo-recorder-channels-*'));return True
    finally:os.close(fd)


def proof(k,d):
    c=k.call;source=setup(c,d);before=c('get_project')
    external=os.environ.get('KIMO_VERIFY_LOUDNESS_REFERENCE')=='1'
    refs=read_sources(source,external)
    deliveries=[dict(layout=name,target_lufs=-23,tolerance_lu=.55,max_true_peak_dbtp=-1) for name,_,_,_ in LAYOUTS]
    no=d/'never'
    base=dict(directory=str(source),expected_manifest_sha256=digest(source/'manifest.json'),dest_dir=str(no),deliveries=deliveries,max_gain_db=24)
    refusals=0
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(MASTER,**args),phrase)
        assert not no.exists() and not list(d.glob('.kimo-recorder-channels-*')) and c('get_project')==before
        refusals+=1
    reject(base|dict(expected_manifest_sha256='0'*64),'manifest SHA256 mismatch')
    reject(base|dict(deliveries=deliveries[:2]),'three layout rules')
    reject(base|dict(min_gain_db=8,max_gain_db=2),'finite gain bounds')
    reject(base|dict(max_output_mib=15),'max_output_mib')
    # M&E-only LFE peak requires a shared gain incompatibly low despite
    # both complete language versions having exact LFE digital silence.
    impossible=copy.deepcopy(deliveries);impossible[1]['max_true_peak_dbtp']=-24
    reject(base|dict(deliveries=impossible),'no feasible shared gain')
    q=d/'loud-dub';transform(source,q,'dub',0,lambda x:x*4)
    reject(base|dict(directory=str(q),expected_manifest_sha256=digest(q/'manifest.json')),'no feasible shared gain')
    shutil.rmtree(q)
    q=d/'silent-original';transform(source,q,'original',0,lambda x:0.)
    reject(base|dict(directory=str(q),expected_manifest_sha256=digest(q/'manifest.json')),'no non-LFE K-weighted signal')
    shutil.rmtree(q)
    q=d/'bad-basis';shutil.copytree(source,q);m=json.loads((q/'manifest.json').read_bytes());m['versions'][2]['me_payloads'][2]['data_sha256']='0'*64
    (q/'manifest.json').write_text(json.dumps(m),'utf8')
    reject(base|dict(directory=str(q),expected_manifest_sha256=digest(q/'manifest.json')),'shared M&E digest binding')
    shutil.rmtree(q)
    p=source/'me'/'stereo.wav';raw=p.read_bytes();st=p.stat();bad=bytearray(raw);bad[-1]^=1
    p.write_bytes(bad);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base,'input full/payload SHA256')
    finally:p.write_bytes(raw);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    results={}
    for tag in ('riff','rf64'):
        dest=d/f'mastered-{tag}'
        result=c(MASTER,**(base|dict(dest_dir=str(dest),container=tag)))
        results[tag]=inspect(dest,result,source,external,refs)
        assert c('get_project')==before
    assert results['riff']['gains_db']==results['rf64']['gains_db'] and results['riff']['native_lufs']==results['rf64']['native_lufs']
    existing=d/'mastered-riff';old={str(p.relative_to(existing)):digest(p) for p in existing.rglob('*') if p.is_file()}
    refused(lambda:c(MASTER,**(base|dict(dest_dir=str(existing)))),'already exists');refusals+=1
    assert old=={str(p.relative_to(existing)):digest(p)for p in existing.rglob('*')if p.is_file()}
    race=comp=False
    if os.environ.get('KIMO_VERIFY_SHARED_MASTER_RACE')=='1':
        race=late_race(c,d,base,source);refusals+=1
        comp=competing(c,d,base);refusals+=1
    assert c('get_project')==before
    result=dict(cases=results,verified_payload_bytes=sum(v['verified_payload_bytes']for v in results.values()),sample_frames=TOTAL,refusals=refusals,
                exact_external_loudness_reference=external,late_source_rehash_race=race,competing_destination_preserved=comp,
                original_sources_offline=True,technical_fixture=True)
    print(json.dumps(result));return result


if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-shared-master-')as td,Kimo(str(exe),timeout=300)as k:
        proof(k,Path(td))

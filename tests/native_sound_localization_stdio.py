"""Verified actual FLOAT32 stem/version reels, not algorithmic separation.

The role labels music/effects/dialogue are arbitrary authored technical
signals, no copyrighted or newly composed music. Every nominal input is
a genuine native cue print assembled by W32, then the project source media
are taken offline. Independent original-word, staged binary32 and FFmpeg
oracles verify every actual output and the shared neutral base.
"""
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile

from native_sound_bed_reel_stdio import (
    Kimo, ROOT, LAYOUTS, SR, ZERO, cue_ref, container_chunks, digest, sha, refused,
    independent_peak, db, almost, kernel, mono, clip, route,
)

TOOL = 'assemble_verified_native_sound_localization'
REEL = 'assemble_verified_native_sound_bed_reel'
BED = 'export_native_sound_bed_package'
START = 1171
COUNTS = [1701, 3007]
TOTAL = sum(COUNTS)
ROLES = ('music', 'effects', 'dialogue', 'dub_dialogue')
OFFSETS = (128, 192, 256, 513)
RATES = (48000, 48000, 48000, 96000)
GAINS = (
    ((1, .5), (.25, -.5, .25, 1.5, 0, 1), (.25, -.5, .25, 1.5, .75, 0, 0, 1)),
    ((-1, .75), (.5, .25, 0, 1.5, 1, 0), (.5, .25, 0, 1.5, -.25, .5, 1, 0)),
    ((.25, -.5), (-.5, .25, 1, -.5, .25, -.25), (-.5, .25, 1, -.5, 0, .25, .25, -.25)),
    ((-.5, .25), (1, -.25, -.5, .25, .25, .5), (1, -.25, -.5, .25, .5, -.5, .25, .5)),
)


def f32(x):
    return struct.unpack('<f', struct.pack('<f', x))[0]


def print_reel(c, d, role, tracks, indices, tag, start=START, encoding='float32'):
    refs = []
    pos = start
    for i, n in enumerate(COUNTS):
        cue = d / f'{role}-cue-{i}'
        c(BED, dest_dir=str(cue), record_start_sample=pos, sample_frames=n,
          record_zero_bwf_time_reference=str(ZERO), encoding=encoding,
          routes=[route(tracks[j], GAINS[j]) for j in indices])
        refs.append(cue_ref(cue))
        pos += n
    reel = d / role
    c(REEL, dest_dir=str(reel), cues=refs, container=tag)
    return reel


def fixture(c, d):
    c('new_project', width=64, height=64, fps=25)
    tracks, paths, lanes = [], [], []
    for j, (role, off, rate) in enumerate(zip(ROLES, OFFSETS, RATES)):
        step = rate // SR
        length = off + step * (TOTAL + 1) + 256
        length += length % 2
        v = [16 * (((i * (15431 + j * 263) + j * 28913) % (96717 + j * 5921)) - 48358)
             for i in range(length)]
        if j < 3:
            # Exact dyadic source words so the independently authored direct
            # original reference sum agrees with this staged neutral fixture.
            # Strong same-sign M/E LFE samples on opposite join sides create
            # real above-unity words without any clipping or hidden gain.
            for n in (COUNTS[0]-1, COUNTS[0], TOTAL-11, 4095, 4096):
                v[off+n] = (5600000, 3000000, -2000000)[j] if n != TOTAL-11 else (1600000, -1600000, 0)[j]
        path = d / f'{role}-technical-{rate}.wav'
        mono(path, v, rate)
        paths.append(path)
        aid = c('import_media', path=str(path))['asset_id']
        c('pin_original_media', asset_ids=[aid])
        tracks.append(clip(c, aid, START, TOTAL, off, rate)['track_id'])
        if step == 1:
            lanes.append([x / 8388608 for x in v[off:off+TOTAL]])
        else:
            h = kernel()
            def sample(k):
                vals = v[k-128:k+129]
                if all(a+b==2*v[k] for a,b in zip(vals[:128], reversed(vals[129:]))):
                    return v[k]/8388608
                return math.fsum(x/8388608*y for x,y in zip(vals,h))
            lanes.append([sample(k) for k in range(off, off+2*TOTAL, 2)])
    reels = {}
    for j, role in enumerate(ROLES):
        reels[role] = print_reel(c,d,role,tracks,[j],'rf64' if j%2 else 'riff')
    reels['original_reference'] = print_reel(c,d,'reference',tracks,[0,1,2],'rf64')
    reels['bad_reference'] = print_reel(c,d,'wrong-reference',tracks,[0,1,3],'riff')
    reels['bad_clock'] = print_reel(c,d,'shifted-dialogue',tracks,[2],'riff',START+1)
    # Genuine incompatible original PCM24 print; quiet dub route fits rails.
    reels['bad_encoding'] = print_reel(c,d,'pcm24-dub',tracks,[3],'riff',encoding='pcm24')
    for path in paths:
        path.rename(path.with_suffix('.offline'))
    return reels, lanes


def expected(lanes, idx):
    nc = len(LAYOUTS[idx][2])
    roles = {r: bytearray() for r in ROLES}
    out = {r: bytearray() for r in ('me', 'original', 'dub')}
    def put(buf,x):
        buf.extend(struct.pack('<f',x))
    for i in range(TOTAL):
        for j in range(nc):
            # Native print starts each speaker accumulator at positive zero.
            parts = [f32(0.0+lane[i]*gain[idx][j]) for lane,gain in zip(lanes,GAINS)]
            for r,x in zip(ROLES,parts):
                put(roles[r],x)
            m,e,d,alt = parts
            me = f32(m+e)
            put(out['me'],me)
            put(out['original'],f32(me+d))
            put(out['dub'],f32(me+alt))
    return {r:bytes(b) for r,b in roles.items()}, {r:bytes(b) for r,b in out.items()}


def check_source_words(reels,lanes):
    for idx,(name,_,_,_) in enumerate(LAYOUTS):
        inputs, outputs = expected(lanes,idx)
        for role,b in inputs.items():
            actual = container_chunks((reels[role]/(name+'.wav')).read_bytes())[0][b'data']
            assert actual==b, (role,name,'independent native input words')
        actual = container_chunks((reels['original_reference']/(name+'.wav')).read_bytes())[0][b'data']
        assert actual==outputs['original'], (name,'independent direct original reference')


def inspect(d,result,reels,lanes,kind,has_dub=True,has_ref=True):
    manifest=json.loads((d/'manifest.json').read_bytes())
    assert digest(d/'manifest.json')==result['manifest_sha256']
    assert manifest['schema']=='kimo.native-production-bed-localization.1'
    assert manifest['container']==kind and manifest['encoding']=='float32'
    assert manifest['clock']==dict(record_start_sample=START,record_end_exclusive=START+TOTAL,
                                  record_zero_bwf_time_reference=ZERO,bwf_time_reference=ZERO+START,sample_frames=TOTAL)
    assert manifest['versions']==result['versions']
    assert manifest['shared_me_verified'] and result['shared_me_verified'] and result['all_sources_reverified']
    assert result['original_reference_matched']==manifest['original_reference_matched']==has_ref
    assert not result['project_changed'] and not result['loudness_certified']
    assert not manifest['source_project_replayed'] and not manifest['dialogue_separation_inferred']
    roles=list(ROLES if has_dub else ROLES[:3])+(['original_reference'] if has_ref else [])
    assert [row['role'] for row in manifest['sources']]==roles
    for row in manifest['sources']:
        role=row['role']; source=reels[role]; m=json.loads((source/'manifest.json').read_bytes())
        assert row['manifest_sha256']==digest(source/'manifest.json') and row['container']==m['container']
        assert row['members']==[{k:o[k] for k in ('layout','file','file_sha256','header_sha256','data_sha256','file_bytes','data_bytes')} for o in m['outputs']]
    versions={row['role']:row for row in result['versions']}
    assert list(versions)==(['me','original','dub'] if has_dub else ['me','original'])
    assert all(v['directory']==r and len(v['outputs'])==3 for r,v in versions.items())
    me_keys=[dict(layout=o['layout'],data_sha256=o['data_sha256']) for o in versions['me']['outputs']]
    assert versions['me']['me_payloads'] is None and versions['original']['me_payloads']==me_keys
    if has_dub:assert versions['dub']['me_payloads']==me_keys
    verified=over=pairs=0
    err=0.
    peaks={}
    for idx,(name,fflayout,speakers,mask) in enumerate(LAYOUTS):
        nc=len(speakers)
        _, want=expected(lanes,idx)
        for role,version in versions.items():
            row=version['outputs'][idx]
            path=d/role/row['file']
            raw=path.read_bytes(); chunks,at,ds=container_chunks(raw); data=chunks[b'data']
            assert row['layout']==name and row['file']==name+'.wav' and row['container']==kind and row['encoding']=='float32'
            assert raw[:4]==kind.encode() and len(data)==TOTAL*nc*4
            assert (ds is not None)==(kind=='RF64')
            if ds is not None:assert ds==(len(raw)-8,len(data),TOTAL,0)
            guid=bytes.fromhex('0300000000001000800000aa00389b71')
            assert struct.unpack('<HHIIHHHHI16s',chunks[b'fmt '])==(0xfffe,nc,SR,SR*nc*4,nc*4,32,22,32,mask,guid)
            assert struct.unpack('<I',chunks[b'fact'])==(TOTAL,)
            assert struct.unpack_from('<QH',chunks[b'bext'],338)==(ZERO+START,0)
            assert (row['file_bytes'],row['data_bytes'],row['file_sha256'],row['header_sha256'],row['data_sha256'])==(len(raw),len(data),sha(raw),sha(raw[:at]),sha(data))
            decoded=subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_f32le','-f','f32le','-'])
            ffinfo=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-of','json',str(path)]))['streams'][0]
            assert (ffinfo['channels'],ffinfo['channel_layout'],ffinfo['duration_ts'],ffinfo['sample_rate'])==(nc,fflayout,TOTAL,'48000')
            assert data==decoded==want[role], (role,name,'staged binary32 actual words')
            if role=='original' and has_ref:
                assert data==container_chunks((reels['original_reference']/(name+'.wav')).read_bytes())[0][b'data']
            vals=[v[0] for v in struct.iter_unpack('<f',data)]
            channels=[vals[j::nc] for j in range(nc)]
            means=[math.fsum(ch)/TOTAL for ch in channels]
            ms=[math.fsum((s-m)**2 for s in ch) for ch,m in zip(channels,means)]
            native_peaks=[]
            assert [o['speaker'] for o in row['speakers']]==speakers
            for ch,s,m in zip(channels,row['speakers'],means):
                p=independent_peak(ch)
                err=max(err,almost(s['estimated_true_peak_linear'],p))
                almost(s['estimated_true_peak_dbtp'],db(p))
                almost(s['mean_dc_linear'],m)
                almost(s['rms_linear'],math.sqrt(math.fsum(v*v for v in ch)/TOTAL))
                assert s['sample_peak_linear']==max(map(abs,ch))
                assert s['over_unity_samples']==sum(abs(v)>1 for v in ch)
                assert s['digital_zero_samples']==sum(v==0 for v in ch)
                over+=s['over_unity_samples']
                native_peaks.append(s['estimated_true_peak_linear'])
                if name=='surround71' and s['speaker']=='LFE':peaks[role]=s['estimated_true_peak_dbtp']
            almost(row['estimated_true_peak_linear'],max(native_peaks))
            assert len(row['pairs'])==nc*(nc-1)//2
            for q,(i,j) in zip(row['pairs'],[(i,j) for i in range(nc) for j in range(i+1,nc)]):
                assert (q['first'],q['second'])==(speakers[i],speakers[j])
                cov=math.fsum((v-means[i])*(w-means[j]) for v,w in zip(channels[i],channels[j]))
                almost(q['centered_correlation'],cov/math.sqrt(ms[i]*ms[j]) if ms[i] and ms[j] else None)
                pairs+=1
            verified+=len(data)
    return dict(verified_bytes=verified,peak_linear_error=err,over_unity_words=over,named_pairs=pairs,lfe_dbtp=peaks)



def rounding_case(c,d):
    """Actual half-ULP tie: regrouping M+E+D would silently invent sound."""
    d=d/'staged-rounding-case';d.mkdir()
    c('new_project',width=64,height=64,fps=25)
    count=7
    reels={}
    for role,value,gain in (('music',4194304,2.),('effects',1,.5),('dialogue',-4194304,2.)):
        src=d/(role+'.wav');mono(src,[value]*16,SR)
        aid=c('import_media',path=str(src))['asset_id'];c('pin_original_media',asset_ids=[aid])
        tid=clip(c,aid,START,count,0,SR)['track_id']
        refs=[];pos=START
        for i,n in enumerate((3,4)):
            dest=d/f'{role}-cue-{i}'
            c(BED,dest_dir=str(dest),record_start_sample=pos,sample_frames=n,
              record_zero_bwf_time_reference=str(ZERO),encoding='float32',
              routes=[route(tid,[[gain]*len(spk) for _,_,spk,_ in LAYOUTS])])
            refs.append(cue_ref(dest));pos+=n
        target=d/(role+'-reel');c(REEL,dest_dir=str(target),cues=refs,container='rf64')
        reels[role]=target
    before=c('get_project');dest=d/'version'
    r=c(TOOL,dest_dir=str(dest),**{role:cue_ref(path) for role,path in reels.items()})
    assert c('get_project')==before and r['shared_me_verified'] and not r['original_reference_matched']
    assert f32(1.+2**-24)==1. and f32((1.+2**-24)-1.)==2**-24
    checked=0
    for name,_,spk,_ in LAYOUTS:
        for role,value in (('music',1.),('effects',2**-24),('dialogue',-1.)):
            b=container_chunks((reels[role]/(name+'.wav')).read_bytes())[0][b'data']
            assert b==struct.pack('<f',value)*(count*len(spk))
        for role,value in (('me',1.),('original',0.)):
            path=dest/role/(name+'.wav')
            b=container_chunks(path.read_bytes())[0][b'data']
            assert b==struct.pack('<f',value)*(count*len(spk))
            checked+=len(b)
    return dict(exact_bytes=checked,stored_me_word=1.,actual_original_word=0.,
                prohibited_regrouped_word=2**-24)


def late_race(c,d,base,music):
    import ctypes,select,threading
    from mcp_client import KimoError
    target=d/'race-music';shutil.copytree(music,target)
    wav=target/'stereo.wav';raw=wav.read_bytes();st=wav.stat()
    bad=bytearray(raw);bad[-1]^=1
    lib=ctypes.CDLL(None,use_errno=True)
    dest=d/'race-output'
    for _ in range(3):
        fd=lib.inotify_init1(0);assert fd>=0
        try:
            assert lib.inotify_add_watch(fd,os.fsencode(wav),0x10)>=0
            fired=threading.Event()
            def mutate():
                if select.select([fd],[],[],15)[0]:
                    os.read(fd,4096);wav.write_bytes(bad);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns));fired.set()
            w=threading.Thread(target=mutate,daemon=True);w.start();err=None
            try:c(TOOL,**(base|dict(dest_dir=str(dest),music=cue_ref(target))))
            except KimoError as e:err=str(e)
            w.join(16);assert not w.is_alive()
            if fired.is_set() and err and 'reviewed localization source changed' in err:
                assert not dest.exists() and not list(d.glob('.kimo-recorder-channels-*'))
                return True
            assert not dest.exists(),'post-copy mutation missed the actual final rehash'
        finally:
            os.close(fd);wav.write_bytes(raw);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    raise AssertionError('live late source digest rejection not exercised')


def proof(k,d):
    c=k.call
    reels,lanes=fixture(c,d)
    check_source_words(reels,lanes)
    before=c('get_project')
    no=d/'never'
    base=dict(dest_dir=str(no),**{r:cue_ref(reels[r]) for r in (*ROLES,'original_reference')},container='auto')
    refusals=0
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**args),phrase)
        assert not no.exists() and not list(d.glob('.kimo-recorder-channels-*')) and c('get_project')==before
        refusals+=1
    reject(base|dict(music=cue_ref(reels['effects'])),'duplicate localization role directory')
    reject(base|dict(dialogue=cue_ref(reels['bad_clock'])),'identical exact record and BWF clock/extent')
    reject(base|dict(dub_dialogue=cue_ref(reels['bad_encoding'])),'native FLOAT32 reel v1')
    reject(base|dict(original_reference=cue_ref(reels['bad_reference'])),'reviewed original printmaster differs')
    reject(base|dict(music=cue_ref(reels['music'])|dict(expected_manifest_sha256='0'*64)),'manifest SHA256 mismatch')
    reject(base|dict(me_requirements=[dict(layout='surround71',max_true_peak_dbtp=0)]),'true peak exceeds')
    reject(base|dict(dub_requirements=[dict(layout='stereo',required_silent=['FL'])]),'actual digital silence/signal')
    reject({k:v for k,v in (base|dict(dub_requirements=[dict(layout='stereo',required_signal=['FL'])])).items() if k!='dub_dialogue'},'dub requirements only')
    reject(base|dict(max_output_mib=15),'max_output_mib')
    c('set_limits',max_samples=TOTAL*16*2)
    try:reject(base,'active aggregate sample budget')
    finally:c('set_limits',max_samples=None)
    stale=reels['effects']/'surround51.wav';raw=stale.read_bytes();st=stale.stat()
    bad=bytearray(raw);bad[-1]^=1;stale.write_bytes(bad);os.utime(stale,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base,'input full/payload SHA256')
    finally:stale.write_bytes(raw);os.utime(stale,ns=(st.st_atime_ns,st.st_mtime_ns))
    def corrupt(name,role,mutate,phrase):
        target=d/name;shutil.copytree(reels[role],target)
        m=json.loads((target/'manifest.json').read_bytes())
        row=m['outputs'][0];p=target/row['file'];b=bytearray(p.read_bytes())
        _,at,_=container_chunks(bytes(b));mutate(b,at);p.write_bytes(b)
        row.update(file_sha256=sha(b),header_sha256=sha(b[:at]),data_sha256=sha(b[at:]))
        (target/'manifest.json').write_text(json.dumps(m),'utf8')
        reject(base|{role:cue_ref(target)},phrase)
    corrupt('wrong-mask','music',lambda b,at:struct.pack_into('<I',b,40,0x60f),'actual reel native representation')
    corrupt('nonfinite','effects',lambda b,at:struct.pack_into('<I',b,at,0x7fc00000),'nonfinite actual FLOAT32')
    # A separately reviewed source with valid words but contradictory genealogy.
    wrong=d/'wrong-lineage';shutil.copytree(reels['music'],wrong)
    m=json.loads((wrong/'manifest.json').read_bytes());m['cues'][1]['reel_start_sample']+=1
    (wrong/'manifest.json').write_text(json.dumps(m),'utf8')
    reject(base|dict(music=cue_ref(wrong)),'contradictory native cue lineage')
    results={}
    for tag in ('riff','rf64'):
        dest=d/('localized-'+tag)
        r=c(TOOL,**(base|dict(dest_dir=str(dest),container=tag)))
        results[tag]=inspect(dest,r,reels,lanes,tag.upper())
        assert c('get_project')==before
    original=d/'localized-riff'
    files={str(p.relative_to(original)):digest(p) for p in original.rglob('*') if p.is_file()}
    refused(lambda:c(TOOL,**(base|dict(dest_dir=str(original)))),'already exists');refusals+=1
    assert files=={str(p.relative_to(original)):digest(p) for p in original.rglob('*') if p.is_file()}
    for r in ('me','original','dub'):
        for name,_,_,_ in LAYOUTS:
            a=(original/r/(name+'.wav')).read_bytes()
            b=(d/'localized-rf64'/r/(name+'.wav')).read_bytes()
            assert container_chunks(a)[0][b'data']==container_chunks(b)[0][b'data']
    # No reconciliation is claimed when a reference is omitted; valid
    # two-version export without a dub is a separate native workflow.
    dest=d/'localized-no-reference'
    r=c(TOOL,**({k:v for k,v in base.items() if k not in ('original_reference','dub_dialogue')}|dict(dest_dir=str(dest))))
    results['no-reference']=inspect(dest,r,reels,lanes,'RIFF',False,False)
    race=False
    if os.environ.get('KIMO_VERIFY_LOCALIZATION_LATE_RACE')=='1':
        race=late_race(c,d,base,reels['music']);refusals+=1
    assert c('get_project')==before
    tie=rounding_case(c,d)
    out=dict(cases=results,verified_bytes=sum(r['verified_bytes'] for r in results.values()),
             actual_staged_rounding_case=tie,
             maximum_peak_linear_error=max(r['peak_linear_error'] for r in results.values()),
             over_unity_words=sum(r['over_unity_words'] for r in results.values()),frames=TOTAL,
             named_pairs=sum(r['named_pairs'] for r in results.values()),refusals=refusals,
             actual_reference_reconciled=True,late_source_rehash_race=race,original_sources_offline=True)
    print(json.dumps(out));return out


if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-localization-') as td,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(td))

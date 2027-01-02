"""Exact physical 5.1/7.1 speaker-to-ear finite convolution, native BWF
clock/crop/full separate decay and source/IR races. Original technical signals.
Optional actual licensed measured MIT KEMAR full separate L/R HRIRs.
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
import zipfile

from production_bwf_stdio import Kimo, ROOT, refused, chunk, sha, decode
from native_room_response_stdio import author as room_author,small_ir,TOOL as ROOM_TOOL
from surround_master_stdio import source as native_source
from mcp_client import KimoError

TOOL='render_verified_native_binaural_monitor'
RATE=48000
REF=720001123
NAMES={'surround51':['FL','FR','FC','LFE','SL','SR'],'surround71':['FL','FR','FC','LFE','BL','BR','SL','SR']}
MASK={'surround51':0x60f,'surround71':0x63f}
ANGLES={'surround51':{'FL':330,'FR':30,'FC':0,'SL':250,'SR':110},'surround71':{'FL':330,'FR':30,'FC':0,'BL':225,'BR':135,'SL':270,'SR':90}}
ARCHIVE_SHA='3fb533f7af95a6c07944f31a2a1d9dca0c77ab525a44865fc508009efb692ef6'
ARCHIVE_URL='https://sound.media.mit.edu/resources/KEMAR/full.zip'
GUID=bytes.fromhex('0100000000001000800000aa00389b71')
FLOAT_GUID=bytes.fromhex('0300000000001000800000aa00389b71')
# Independent chronological evaluation of the four published Annex 2
# example phases (Q13). No native ring or interpolation code is reused.
PHASE=[
 (14,90,-161,272,-487,1125,7964,-838,390,-218,122,-68),
 (-239,240,-424,730,-1364,3810,6388,-1641,832,-477,271,-155),
 (-155,271,-477,832,-1641,6388,3810,-1364,730,-424,240,-239),
 (-68,122,-218,390,-838,7964,1125,-487,272,-161,90,14),
]

def f32(v):return struct.unpack('<f',struct.pack('<f',v))[0]
def fwords(v):return b''.join(struct.pack('<f',x)for x in v)
def ff(path):return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_f32le','-f','f32le','-'])
def pin(path):return dict(path=str(path),expected_sha256=sha(path.read_bytes()))
def ir_wave(h,rate=RATE,fact=None):
    fmt=struct.pack('<HHIIHHH',3,1,rate,rate*4,4,32,0);data=fwords(h)
    body=b'WAVE'+chunk(b'fmt ',fmt)+chunk(b'fact',struct.pack('<I',len(h)if fact is None else fact))+chunk(b'data',data)
    return b'RIFF'+struct.pack('<I',len(body))+body

def author_bed(path,layout,rows,encoding,rf64,ref=REF,mask=None,bad_fact=False,bad_ds=False,extra=b''):
    names=NAMES[layout];nc=len(names);width=3 if encoding=='pcm24'else 4;frames=len(rows)
    actual=[[round(v*8388608)/8388608 if width==3 else f32(v)for v in x]for x in rows]
    data=(b''.join(round(v*8388608).to_bytes(3,'little',signed=True)for row in actual for v in row)if width==3 else fwords(v for row in actual for v in row))
    fmt=struct.pack('<HHIIHHHHI16s',0xfffe,nc,RATE,RATE*nc*width,nc*width,width*8,22,width*8,MASK[layout]if mask is None else mask,GUID if width==3 else FLOAT_GUID)
    bext=bytearray(602);bext[:26]=b'Independent technical test';bext[256:260]=b'Test';struct.pack_into('<Q',bext,338,ref)
    body=b'WAVE'+chunk(b'bext',bext)+chunk(b'fmt ',fmt)
    if width==4:body+=chunk(b'fact',struct.pack('<I',frames+int(bad_fact)))
    body+=chunk(b'data',data,0xffffffff if rf64 else None)+extra
    if rf64:
        ds=chunk(b'ds64',struct.pack('<QQQI',len(body)+36,len(data),frames+int(bad_ds),0));body=body[:4]+ds+body[4:]
    path.write_bytes((b'RF64'+struct.pack('<I',0xffffffff)if rf64 else b'RIFF'+struct.pack('<I',len(body)))+body)
    return actual,data

def signal(layout,n,encoding,only_lfe=False,measured=False):
    nc=len(NAMES[layout]);rows=[[0.]*nc for _ in range(n)];marks={}
    for ch,name in enumerate(NAMES[layout]):
        at=(47+ch*750)if measured else 23+ch*101
        if only_lfe and name!='LFE':continue
        value=(.125 if ch%2==0 else -.125)
        if encoding=='float32'and not measured and ch==2:value=1.75
        rows[at][ch]=value;marks[name]=(at,value)
    rng=random.Random(41412+nc)
    start=6200 if measured else 1580
    for i in range(start,min(n-10,start+1800)):
        for ch,name in enumerate(NAMES[layout]):
            if only_lfe and name!='LFE':continue
            rows[i][ch]=rng.uniform(-.032,.032)
    # Complete nonzero last-source-frame gives real emitted decay.
    for ch,name in enumerate(NAMES[layout]):
        if not only_lfe or name=='LFE':rows[-1][ch]=(-1)**ch*.0625
    return rows,marks

def write_pair(d,name,left,right,gain=1.):
    l=d/(name+'-left.wav');r=d/(name+'-right.wav');l.write_bytes(ir_wave(left));r.write_bytes(ir_wave(right));
    return dict(speaker=name,left=pin(l),right=pin(r),gain_linear=gain),([f32(v)for v in left],[f32(v)for v in right],gain)

def small_pairs(d,layout,lfe,room_pair=None):
    rows=[];kernels={}
    for i,name in enumerate(NAMES[layout]):
        if name=='LFE'and lfe=='explicit_exclude':continue
        if name=='FC'and room_pair is not None:
            left,right=room_pair;h1=[v[0]for v in struct.iter_unpack('<f',decode(left.read_bytes())[b'data'])];h2=[v[0]for v in struct.iter_unpack('<f',decode(right.read_bytes())[b'data'])]
            pair=dict(speaker=name,left=pin(left),right=pin(right),gain_linear=1.);k=(h1,h2,1.)
        else:
            n=257+i*7;left=[0.]*n;right=[0.]*n
            for pos,val in [(3+i,1.25 if name=='FC'else .5),(26+i,-.125),(n-1,.03125)]:left[pos]=val
            for pos,val in [(7+2*i,-.375),(89+i,.25),(n-2,-.0625)]:right[pos]=val
            pair,k=write_pair(d,name,left,right,[1.,.75,1.25,.5][i%4])
        rows.append(pair);kernels[name]=k
    return rows,kernels

def licensed_pairs(d,layout):
    import numpy as np
    from scipy.signal import resample_poly
    archive=Path(os.environ['KIMO_KEMAR_ARCHIVE']).resolve(strict=True);raw=archive.read_bytes();assert sha(raw)==ARCHIVE_SHA
    rows=[];k={};provenance=[];orig=d/'original-measured-ears';orig.mkdir()
    with zipfile.ZipFile(archive)as z:
        for name,angle in ANGLES[layout].items():
            converted=[];members=[]
            for ear in ('L','R'):
                member=f'elev0/{ear}0e{angle:03d}a.wav';data=z.read(member);(orig/Path(member).name).write_bytes(data)
                with wave_std.open(io.BytesIO(data))as f:
                    assert (f.getnchannels(),f.getsampwidth(),f.getframerate(),f.getnframes())==(1,2,44100,512)
                    x=np.frombuffer(f.readframes(512),dtype='<i2').astype(np.float64)/32768.
                h=resample_poly(x,160,147).astype(np.float32);assert len(h)==558;converted.append(h.tolist())
                members.append(dict(ear=ear,source_member=member,member_sha256=sha(data),source_peak_index=int(np.argmax(np.abs(x))),converted_peak_index=int(np.argmax(np.abs(h)))))
            pair,coeff=write_pair(d,name,*converted,1.);rows.append(pair);k[name]=coeff
            provenance.append(dict(speaker=name,actual_clockwise_azimuth_deg=angle,elevation_deg=0,left=members[0],right=members[1],explicit_sample_rate_conversion='scipy.signal.resample_poly(160,147)',input_samples=512,output_samples=558))
    notice='MIT Media Lab KEMAR HRTF measurements (1994), Bill Gardner and Keith Martin. Source: https://sound.media.mit.edu/resources/KEMAR.html. Public research/commercial use with author attribution. Real separate raw ears; no symmetry/mirroring. Original documented measurement includes common crop and measurement apparatus transfer. Independent 44.1→48 kHz conversion only; no per-ear normalization or onset trim.\n'
    (orig/'ATTRIBUTION.txt').write_text(notice,encoding='utf8')
    return rows,k,dict(source_url=ARCHIVE_URL,source_sha256=ARCHIVE_SHA,usage_source='https://sound.media.mit.edu/resources/KEMAR.html',authors='Bill Gardner and Keith Martin, MIT Media Lab, 1994',measurement_document='https://sound.media.mit.edu/resources/KEMAR/hrtfdoc.txt',actual_measured_ears=provenance,not_personalized=True)

def convolve(rows,layout,kernels,large=False):
    n=len(rows);m=max(len(h[0])for h in kernels.values());length=n+m-1;expected=[[0.,0.]for _ in range(length)]
    if large:
        import numpy as np
        from scipy.signal import fftconvolve
        x=np.asarray(rows,dtype=np.float64);y=np.zeros((length,2))
        for j,name in enumerate(NAMES[layout]):
            if name not in kernels:continue
            l,r,g=kernels[name]
            for ear,h in enumerate((l,r)):
                a=fftconvolve(x[:,j],np.asarray(h,dtype=np.float64))*g;y[:len(a),ear]+=a
        return y.astype(np.float32).tolist()
    # Direct independent finite sparse-or-dense real convolution, no FFT or
    # block partitioning; every sample of the complete programme/tail.
    for j,name in enumerate(NAMES[layout]):
        if name not in kernels:continue
        l,r,g=kernels[name]
        for ear,h in enumerate((l,r)):
            taps=[(k,v*g)for k,v in enumerate(h)if v!=0.]
            for i,row in enumerate(rows):
                v=row[j]
                if v:
                    for k,w in taps:expected[i+k][ear]+=v*w
    return [[f32(v)for v in row]for row in expected]

def independent_peak(rows):
    # Scan actual reopened chronological words including real entire finite
    # reconstruction tail; 11 zero frames beyond output and beginning.
    sample=[max(abs(row[ch])for row in rows)for ch in range(2)];peak=sample[:]
    over=[sum(abs(row[ch])>1. for row in rows)for ch in range(2)]
    zero=[0.,0.];pad=[zero]*11+rows+[zero]*11
    for i in range(len(rows)+11):
        window=pad[i:i+12][::-1]
        for ch in range(2):
            for p in PHASE:peak[ch]=max(peak[ch],abs(math.fsum(row[ch]*coef for row,coef in zip(window,p))/8192.))
    return dict(sample_peak_linear=sample,true_peak_linear=peak,samples_over_unity=over)

def verify_peak(rows,report):
    expected=independent_peak(rows);err=0.
    for k in ('sample_peak_linear','true_peak_linear'):
        for x,y in zip(expected[k],report[k]):err=max(err,abs(x-y));assert abs(x-y)<1e-11,(k,x,y)
    assert expected['samples_over_unity']==report['samples_over_unity']
    return err

def result_member(root,o,expected,ref):
    path=root/o['file'];raw=path.read_bytes();c=decode(raw);assert sha(raw)==o['file_sha256']
    assert struct.unpack('<HHIIHHHHI16s',c[b'fmt '])==(0xfffe,2,RATE,RATE*8,8,32,22,32,3,FLOAT_GUID)
    assert struct.unpack_from('<Q',c[b'bext'],338)[0]==ref and struct.unpack('<I',c[b'fact'])==(len(expected),)
    b=c[b'data'];assert b==ff(path)and sha(b)==o['data_sha256']and len(b)==len(expected)*8
    act=[list(v)for v in struct.iter_unpack('<ff',b)];wanted=fwords(v for row in expected for v in row)
    exact=sum(b[i:i+4]==wanted[i:i+4]for i in range(0,len(b),4));err=max(abs(a-v)for row,refrow in zip(act,expected)for a,v in zip(row,refrow))
    assert all(abs(a-v)<=max(2e-7,abs(v)*1.2e-7)for row,refrow in zip(act,expected)for a,v in zip(row,refrow)),err
    return b,act,dict(bytes=len(b),words=len(b)//4,exact_words=exact,max_error=err,peak_error=verify_peak(act,o['peaks']),pcm_sha256=sha(b))

def check_case(c,d,layout,encoding,rf64,pairs,kernels,lfe,large=False,native_master=False,only_lfe=False):
    n=8193 if large else 4103;rows,marks=signal(layout,n,encoding,only_lfe,large);src=d/'source-bed.wav'
    if native_master:
        c('new_project',width=64,height=64,fps=25);n=5760
        imp=d/'native-master-input.wav';native_source(imp,6,[(35+ch*700,ch,(-1)**ch*1000000)for ch in range(6)])
        a=c('import_media',path=str(imp))['asset_id'];track=c('add_audio_clip',asset_id=a,start=0,duration=n/RATE)['track_id'];c('set_surround_mix',graph={'routes':[{'track_id':track,'source':'native_5_1','bus':'monitor'}],'buses':[{'id':'monitor'}]})
        c('export_surround_float_master',path=str(src),timeline_origin_samples=str(REF))
        raw=decode(src.read_bytes())[b'data'];rows=[list(v)for v in struct.iter_unpack('<6f',raw)];assert len(rows)==n;encoding='float32';marks={}
    else:rows,raw=author_bed(src,layout,rows,encoding,rf64)
    state=c('get_project');req=dict(source_path=str(src),expected_sha256=sha(src.read_bytes()),dest_dir=str(d/'unused'),layout=layout,speaker_pairs=pairs,lfe_policy=lfe,crop_start_sample=0,crop_frames=n,include_tail=True)
    expected=convolve(rows,layout,kernels,large);m=len(expected)-n+1
    out=d/'monitor';initial=src.read_bytes();source_sha=sha(initial);r=c(TOOL,**(req|dict(dest_dir=str(out))));assert not r['project_changed']and r['source_unchanged']and r['actual_words_verified']
    manifest=(out/'manifest.json').read_bytes();j=json.loads(manifest);assert sha(manifest)==r['manifest_sha256'];assert j['source_file_sha256']==j['source_consumed_file_sha256']==source_sha and j['source_data_sha256']==sha(raw)and j['source_frames']==n
    assert j['source_channel_mask']==MASK[layout]and j['source_bwf_time_reference']==REF and j['source_speakers']==NAMES[layout]and j['source_encoding']==encoding
    assert j['source_container']==('RF64'if rf64 else'RIFF') and j['full_clock_processing']['processed_full_frames']==n and j['full_clock_processing']['processed_full_tail_frames']==m-1
    assert j['published_tail_frames']==m-1 and not j['normalization_applied']and not j['onset_trimmed']and not j['delivery_master']
    for i,role in enumerate(j['source_roles']):
        name=NAMES[layout][i];assert role['speaker']==name and role['physical_channel_index']==i+1
        assert role['input_nonzero_samples']==sum(row[i]!=0. for row in rows)and role['input_peak_linear']==max(abs(row[i])for row in rows)
        if name not in kernels:assert role['pair'] is None and name=='LFE'
        else:
            p=next(p for p in pairs if p['speaker']==name);assert role['pair']['left']['file_sha256']==p['left']['expected_sha256']and role['pair']['right']['file_sha256']==p['right']['expected_sha256'] and role['pair']['left']['consumed_file_sha256_verified'] and role['pair']['right']['consumed_file_sha256_verified']
    assert j['lfe_omitted_nonzero_samples']==(sum(row[3]!=0. for row in rows)if lfe=='explicit_exclude'else 0)
    b,actual,metrics=result_member(out,j['outputs'][0],expected[:n],REF)
    t,decay,tmetrics=result_member(out,j['outputs'][1],expected[n:],REF+n);assert len(decay)==m-1
    joined_err=verify_peak(actual+decay,j['joined_emitted_peak_measurement'])
    # Same full-source implementation must remain byte-identical in a
    # non-hop-aligned interior crop, with permuted request pair order.
    crop_start=1723;crop_count=1231;crop_dir=d/'crop';cr=c(TOOL,**(req|dict(dest_dir=str(crop_dir),crop_start_sample=crop_start,crop_frames=crop_count,include_tail=False,speaker_pairs=list(reversed(pairs)))))
    cm=json.loads((crop_dir/'manifest.json').read_bytes());cb,_,crop_metrics=result_member(crop_dir,cm['outputs'][0],expected[crop_start:crop_start+crop_count],REF+crop_start)
    assert cb==b[crop_start*8:(crop_start+crop_count)*8]and cm['published_tail_frames']==0 and cm['full_clock_processing']==j['full_clock_processing']
    assert c('get_project')==state and src.read_bytes()==initial
    cues=[]
    if large:
        for name,(i,amp)in marks.items():
            if name not in kernels:continue
            left_hrir,right_hrir,g=kernels[name];n0=len(left_hrir);v=actual[i:i+n0];lc=max(range(n0),key=lambda k:abs(v[k][0]));rc=max(range(n0),key=lambda k:abs(v[k][1]));
            le=max(range(n0),key=lambda k:abs(left_hrir[k]));re=max(range(n0),key=lambda k:abs(right_hrir[k]));assert (lc,rc)==(le,re),(name,lc,rc,le,re)
            lev=20*math.log10(math.sqrt(math.fsum(x[0]*x[0]for x in v)/math.fsum(x[1]*x[1]for x in v)))
            cues.append(dict(speaker=name,actual_left_peak_index=lc,actual_right_peak_index=rc,right_minus_left_peak_samples=rc-lc,actual_left_over_right_energy_db=lev,preview=dict(left=[x[0]for x in v[:200]],right=[x[1]for x in v[:200]])))
    if only_lfe:assert b==bytes(len(b))and t==bytes(len(t))and j['lfe_omitted_nonzero_samples']>0
    return dict(main=metrics,tail=tmetrics,crop=crop_metrics,joined_peak_error=joined_err,source_frames=n,tail_frames=m-1,actual_source_is_native_master=native_master,source_sha256=source_sha,manifest_sha256=r['manifest_sha256'],actual_full_source_identical_crop=True,lfe_omitted_nonzero_samples=j['lfe_omitted_nonzero_samples'],cues=cues,actual_over_unity_words=sum(j['outputs'][0]['peaks']['samples_over_unity']),case_name=d.name),src,req,rows

def race(c,d,src,req,kind):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    raw=src.read_bytes();st=src.stat();dest=d/('race-'+kind)
    try:
        competing=kind=='competing';assert lib.inotify_add_watch(fd,os.fsencode(d if competing else src),0x100 if competing else 0x10)>=0
        fired=threading.Event()
        def react():
            if not select.select([fd],[],[],30)[0]:return
            event=os.read(fd,4096)
            if competing:
                if b'.kimo-recorder-channels-' not in event:return
                dest.mkdir();(dest/'sentinel').write_bytes(b'prior monitor')
            else:
                b=bytearray(raw);b[-1]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
            fired.set()
        t=threading.Thread(target=react,daemon=True);t.start();err=None
        try:c(TOOL,**(req|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        t.join(31);assert fired.is_set()and err,err
        if competing:assert ('exist'in err.lower()or'publish'in err.lower())and(dest/'sentinel').read_bytes()==b'prior monitor'and len(list(dest.iterdir()))==1,err
        else:assert 'reviewed binaural monitor source/IR changed'in err and not dest.exists(),err
        assert not list(d.glob('.kimo-recorder-channels-*'));return True
    finally:
        os.close(fd)
        if kind!='competing':src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))

def late_stage_race(c,d,req,kind):
    # Attack only after the completed manifest writer closes. The final
    # package must not publish changed PCM or an undeclared foreign member.
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    dest=d/('late-stage-'+kind);fired=threading.Event();errors=[]
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d),0x100)>=0
        def react():
            try:
                assert select.select([fd],[],[],40)[0];events=os.read(fd,8192)
                assert b'.kimo-recorder-channels-' in events
                stages=list(d.glob('.kimo-recorder-channels-*'));assert len(stages)==1;stage=stages[0]
                assert lib.inotify_add_watch(fd,os.fsencode(stage),0x8)>=0
                deadline=time.monotonic()+40
                while time.monotonic()<deadline:
                    if not select.select([fd],[],[],max(0,deadline-time.monotonic()))[0]:break
                    if b'manifest.json' not in os.read(fd,8192):continue
                    if kind=='extra':(stage/'late-unreviewed-member').write_bytes(b'not in reviewed manifest')
                    else:
                        p=stage/'binaural-monitor.wav';raw=bytearray(p.read_bytes());st=p.stat();raw[-1]^=1;p.write_bytes(raw);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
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
    c=k.call;c('new_project',width=64,height=64,fps=25);room=d/'w41-measured-pair';room.mkdir()
    rr,ar,_,_=room_author(room,small_ir(),2048,rf64=False);r=c(ROOM_TOOL,**(ar|dict(dest_dir=str(room/'actual-measured')))); assert len(r['outputs'])==2
    measured_pair=tuple(room/'actual-measured'/o['file']for o in r['outputs'])
    cases={}
    for name,layout,enc,rf64,lfe,native,silence in [
        ('synthetic51','surround51','pcm24',False,'explicit_exclude',False,False),
        ('synthetic71','surround71','float32',True,'reviewed_pair',False,False),
        ('native-master51','surround51','float32',False,'explicit_exclude',True,False),
        ('lfe-only51','surround51','pcm24',False,'explicit_exclude',False,True)]:
        nd=d/name;nd.mkdir();p,h=small_pairs(nd,layout,lfe,measured_pair if native else None)
        case,src,req,rows=check_case(c,nd,layout,enc,rf64,p,h,lfe,native_master=native,only_lfe=silence);cases[name]=case
        if name=='synthetic71':bad_dir=nd;bad_src=src;bad_req=req;bad_rows=rows
    assert cases['synthetic71']['actual_over_unity_words']>0
    state=c('get_project');refusals=0
    def reject(req,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**req),phrase);assert not Path(req['dest_dir']).exists()and not list(bad_dir.glob('.kimo-recorder-channels-*'))and c('get_project')==state;refusals+=1
    req=bad_req;src=bad_src;nd=bad_dir
    reject(req|dict(expected_sha256='0'*64),'full SHA256')
    reject(req|dict(speaker_pairs=req['speaker_pairs'][:-1]),'every full-range speaker')
    reject(req|dict(speaker_pairs=req['speaker_pairs'][:-1]+[req['speaker_pairs'][0]]),'one explicit pair')
    reject(req|dict(lfe_policy='explicit_exclude'),'LFE must match')
    reject(req|dict(crop_frames=req['crop_frames']+1),'crop outside')
    reject(req|dict(crop_frames=req['crop_frames']-1),'tail requires selected crop')
    for name,kwargs,phrase in [('bad-mask',dict(mask=0x60f),'physical speaker mask'),('bad-fact',dict(bad_fact=True),'fact/ds64'),('bad-ds',dict(bad_ds=True),'fact/ds64'),('bad-clock',dict(ref=RATE*86400-10),'crosses native day'),('opaque',dict(extra=chunk(b'axml',b'other layout')),'assignment-changing')]:
        path=nd/(name+'.wav');author_bed(path,'surround71',bad_rows,'float32',True,**kwargs);reject(req|dict(source_path=str(path),expected_sha256=sha(path.read_bytes())),phrase)
    unknown=nd/'bad-nan-source.wav';a=copy.deepcopy(bad_rows);a[7][0]=float('nan');author_bed(unknown,'surround71',a,'float32',True);reject(req|dict(source_path=str(unknown),expected_sha256=sha(unknown.read_bytes())),'nonfinite actual input PCM')
    def ir_reject(h,phrase,rate=RATE,fact=None):
        p=nd/('negative-ir-'+str(refusals)+'.wav');p.write_bytes(ir_wave(h,rate,fact));pairs=copy.deepcopy(req['speaker_pairs']);pairs[0]['left']=pin(p);reject(req|dict(speaker_pairs=pairs),phrase)
    ir_reject([.25,0.],'identical causal sample support length')
    ir_reject([.25]*257,'mono 48 kHz',rate=44100)
    ir_reject([.25]*257,'coefficient frames/fact',fact=256)
    ir_reject([float('nan')]*257,'nonfinite or identically silent')
    ir_reject([0.]*257,'nonfinite or identically silent')
    pairs=copy.deepcopy(req['speaker_pairs']);pairs[0]['left']['expected_sha256']='1'*64;reject(req|dict(speaker_pairs=pairs),'full SHA256')
    def same_stat(path):
        raw=path.read_bytes();st=path.stat();v=bytearray(raw);v[-1]^=1;path.write_bytes(v);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:reject(req,'full SHA256')
        finally:path.write_bytes(raw);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
    same_stat(src);ir=Path(req['speaker_pairs'][0]['left']['path']);same_stat(ir)
    old=nd/'monitor';prior={p.name:sha(p.read_bytes())for p in old.iterdir()};refused(lambda:c(TOOL,**(req|dict(dest_dir=str(old)))),'already exists');refusals+=1;assert prior=={p.name:sha(p.read_bytes())for p in old.iterdir()}
    late=late_ir=comp=late_child=late_extra=False
    if os.environ.get('KIMO_VERIFY_BINAURAL_RACE')=='1':
        late=race(c,nd,src,req,'source');late_ir=race(c,nd,ir,req,'ir');comp=race(c,nd,src,req,'competing');refusals+=3;assert c('get_project')==state
        long_src=nd/'late-stage-source.wav';long_rows=bad_rows*16;author_bed(long_src,'surround71',long_rows,'float32',True);long_req=req|dict(source_path=str(long_src),expected_sha256=sha(long_src.read_bytes()),crop_frames=len(long_rows))
        late_child=late_stage_race(c,nd,long_req,'child');late_extra=late_stage_race(c,nd,long_req,'extra');refusals+=2;assert c('get_project')==state
    provenance={}
    if os.environ.get('KIMO_VERIFY_BINAURAL_REFERENCE')=='1':
        for layout,enc,rf64 in [('surround51','pcm24',False),('surround71','float32',True)]:
            name='measured-'+layout;nd=d/name;nd.mkdir();p,h,provenance[name]=licensed_pairs(nd,layout);case,_,_,_=check_case(c,nd,layout,enc,rf64,p,h,'explicit_exclude',True);cases[name]=case
    rows=[part for case in cases.values()for part in (case['main'],case['tail'])]
    output=dict(cases=cases,measured_hrir_provenance=provenance,actual_w41_pair_manifest_sha256=r['manifest_sha256'],verified_payload_bytes=sum(r['bytes']for r in rows),verified_output_words=sum(r['words']for r in rows),exact_independent_output_words=sum(r['exact_words']for r in rows),max_independent_pcm_error=max(r['max_error']for r in rows),max_independent_peak_error=max(max(r['peak_error']for r in rows),max(v['joined_peak_error']for v in cases.values())),actual_over_unity_words=sum(v['actual_over_unity_words']for v in cases.values()),actual_exact_crop_cases=len(cases),refusals=refusals,late_source_race=late,late_ir_race=late_ir,competing_destination_preserved=comp,late_stage_child_refused=late_child,late_stage_extra_refused=late_extra,technical_signals_only=True)
    print(json.dumps({k:v for k,v in output.items()if k not in ('cases','measured_hrir_provenance')}));return output

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',str(ROOT/'target'/'release'/('kimo-mcp.exe'if os.name=='nt'else'kimo-mcp')))).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-binaural-monitor-')as t,Kimo(str(exe),timeout=300)as k:proof(k,Path(t))

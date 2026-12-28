"""Actual cinema 5.1 SMPTE PCM24 MXF wrap and exact edit-unit oracle.
Original nonmusical signed technical signals only. Optional trusted SDK
integration; the no-SDK native gate must fail closed on a valid request.
"""
import copy
import ctypes
import hashlib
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
    Kimo, ROOT, SR, ZERO, LAYOUTS, mono, clip, kernel, route, cue_ref,
    container_chunks, digest, sha, refused,
)
from mcp_client import KimoError

TOOL='export_verified_cinema_sound_track'
BED='export_native_sound_bed_package'
REEL='assemble_verified_native_sound_bed_reel'
START=6000
COUNTS=[4000,2000,6000]
TOTAL=sum(COUNTS)
UNIT=36000
LABEL=bytes.fromhex('060e2b340401010b0402021003010100')
OPATOM=bytes.fromhex('060e2b34040101020d01020110000000')
ESSENCE=bytes.fromhex('060e2b34010201010d01030116010101')
WAVE=bytes.fromhex('060e2b34025301010d01010101014800')
INDEX=bytes.fromhex('060e2b34025301010d01020101100100')
SOURCE=bytes.fromhex('060e2b34025301010d01010101013700')
PRIMER=bytes.fromhex('060e2b34020501010d01020101050100')
RIP=bytes.fromhex('060e2b34020501010d01020101110100')
PARTS=[bytes.fromhex('060e2b34020501010d0102010102'+'0400'),bytes.fromhex('060e2b34020501010d0102010103'+'0400'),bytes.fromhex('060e2b34020501010d0102010104'+'0400')]
GAINS=[
 [[1,.5],[1,-.5,.25,0,.75,-.25],[1,-.5,.25,0,.75,-.25,.5,0]],
 [[-.25,.5],[.5,.25,0,1,-.25,.5],[.5,.25,0,1,-.25,.5,0,1]],
]


def setup(c,d):
    c('new_project',width=64,height=64,fps=25)
    a=[16*((i*12347)%113711-56855) for i in range(TOTAL+256)]
    b=[16*((i*23459+789)%106031-53015) for i in range(2*TOTAL+1026)]
    for i in (1999,2000,3999,4000,5999,6000,11999):a[128+i]=900000+16*(i%4096)
    paths=[];tracks=[]
    for i,(v,off,rate) in enumerate(((a,128,48000),(b,513,96000))):
        path=d/f'channel-source-{rate}.wav';mono(path,v,rate);paths.append(path)
        aid=c('import_media',path=str(path))['asset_id'];c('pin_original_media',asset_ids=[aid])
        tracks.append(clip(c,aid,START,TOTAL,off,rate)['track_id'])
    h=kernel()
    def fir(center):
        w=b[center-128:center+129]
        if all(x+y==2*b[center] for x,y in zip(w[:128],reversed(w[129:]))):return b[center]/8388608
        return math.fsum(x/8388608*y for x,y in zip(w,h))
    lanes=[[x/8388608 for x in a[128:128+TOTAL]],[fir(i) for i in range(513,513+2*TOTAL,2)]]
    raw=bytearray()
    for i in range(TOTAL):
        for ch in range(6):
            v=sum(lane[i]*gain[1][ch] for lane,gain in zip(lanes,GAINS))*8388608
            assert -8388608<=v<=8388607
            n=math.floor(v+.5) if v>=0 else math.ceil(v-.5)
            raw.extend(n.to_bytes(3,'little',signed=True))
    def reel(label,encoding='pcm24',start=START,counts=COUNTS,container='riff'):
        refs=[];pos=start
        for i,n in enumerate(counts):
            dest=d/f'{label}-cue-{i}'
            c(BED,dest_dir=str(dest),record_start_sample=pos,sample_frames=n,record_zero_bwf_time_reference=str(ZERO),encoding=encoding,
              routes=[route(t,g) for t,g in zip(tracks,GAINS)])
            pos+=n;refs.append(cue_ref(dest))
        target=d/label;c(REEL,dest_dir=str(target),cues=refs,container=container)
        return target
    reels=dict(riff=reel('riff'),rf64=reel('rf64',container='rf64'),bad_count=reel('partial-edit-unit',counts=[4000,2001,6000]),
               bad_start=reel('unaligned-record-start',start=START+1),bad_encoding=reel('float32',encoding='float32'))
    for p in paths:p.rename(p.with_suffix('.offline'))
    for key in ('riff','rf64'):
        data=container_chunks((reels[key]/'surround51.wav').read_bytes())[0][b'data']
        assert data==raw,(key,'reviewed native source words not independent!')
    return reels,bytes(raw)


def parse_klv(b):
    p=0;out=[]
    while p<len(b):
        start=p
        k=b[p:p+16];assert len(k)==16 and k[:4]==bytes.fromhex('060e2b34')
        a=b[p+16]
        if a&128:
            n=a&127;assert 0<n<=8
            length=int.from_bytes(b[p+17:p+17+n],'big');p+=17+n
        else:length=a;p+=17
        end=p+length;assert end<=len(b)
        out.append((k,start,p,b[p:end]));p=end
    assert p==len(b)
    return out


def tlv(v):
    a=0;out={}
    while a<len(v):
        tag,n=struct.unpack_from('>HH',v,a);a+=4
        assert tag not in out
        out[tag]=v[a:a+n];assert len(out[tag])==n;a+=n
    assert a==len(v)
    return out


def inspect(dest,r,source,want,bridge):
    m=json.loads((dest/'manifest.json').read_bytes())
    assert r['manifest_sha256']==digest(dest/'manifest.json')
    assert m['schema']=='kimo.native-cinema-sound-track.1'
    assert m['file']=='sound.mxf' and m['source_pcm_untouched'] and m['native_klv_index_descriptor_verified']
    assert r['source_reverified'] and r['sdk_reopened_verified'] and r['native_klv_index_descriptor_verified']
    assert not r['project_changed'] and not r['dci_certified'] and not r['full_dcp_package']
    assert not m['encrypted'] and not m['uses_hmac'] and not m['dci_certified'] and not m['full_dcp_package']
    assert m['speaker_order']==['FL','FR','FC','LFE','SL','SR'] and m['encoding']=='pcm24'
    assert m['channel_assignment_ul']==LABEL.hex() and m['operational_pattern_ul']==OPATOM.hex()
    assert m['edit_rate']==[24,1] and m['samples_per_edit_unit']==2000 and m['bytes_per_edit_unit']==UNIT
    assert (m['edit_units'],m['sample_frames'],m['record_start_sample'],m['record_end_exclusive'],m['record_start_edit_unit'],m['bwf_time_reference'])==(TOTAL//2000,TOTAL,START,START+TOTAL,START//2000,ZERO+START)
    sm=json.loads((source/'manifest.json').read_bytes())
    s=sm['outputs'][1]
    assert m['reviewed_reel_manifest_sha256']==digest(source/'manifest.json')
    assert (m['selected_source_file_sha256'],m['selected_source_data_sha256'],m['selected_source_header_sha256'])==(s['file_sha256'],s['data_sha256'],s['header_sha256'])
    assert m['trusted_bridge_sha256']==digest(bridge) and m['sdk_source_commit']=='d53aac87d1e52d71bbc47631911e75e01e6ad328'
    assert set(p.name for p in dest.iterdir())=={'sound.mxf','manifest.json'},'private bridge/raw PCM leaked into deliverable'
    path=dest/'sound.mxf';raw=path.read_bytes();packets=parse_klv(raw)
    assert (m['file_bytes'],m['file_sha256'],m['data_bytes'],m['data_sha256'])==(len(raw),sha(raw),len(want),sha(want))
    assert r['file_sha256']==m['file_sha256'] and r['data_sha256']==m['data_sha256']
    assert r['asset_uuid']==m['asset_uuid']
    get=lambda key:[x for x in packets if x[0]==key]
    e=get(ESSENCE)
    assert len(e)==TOTAL//2000 and all(len(x[3])==UNIT and x[2]-x[1]==20 for x in e)
    assert b''.join(x[3] for x in e)==want
    assert all(e[i+1][1]-e[i][1]==UNIT+20 for i in range(len(e)-1))
    [[_,_,_,desc]]=get(WAVE)
    t=tlv(desc)
    assert t[0x3d32]==LABEL and t[0x3001]==struct.pack('>II',24,1) and t[0x3002]==struct.pack('>Q',len(e))
    assert t[0x3d03]==struct.pack('>II',48000,1) and t[0x3d07]==struct.pack('>I',6) and t[0x3d01]==struct.pack('>I',24)
    assert t[0x3d0a]==struct.pack('>H',18) and t[0x3d09]==struct.pack('>I',864000)
    assert m['wave_audio_descriptor_sha256']==sha(desc)
    [[_,_,_,primer]]=get(PRIMER)
    n,size=struct.unpack_from('>II',primer);assert size==18 and len(primer)==8+n*18
    binding={struct.unpack_from('>H',primer,8+18*i)[0]:primer[10+18*i:26+18*i] for i in range(n)}
    assert binding[0x3d32]==bytes.fromhex('060e2b34010101070402010105000000')
    [[_,_,_,sp]]=get(SOURCE)
    assert tlv(sp)[0x4401][-16:].hex()==m['asset_uuid']
    [[_,_,_,idx]]=get(INDEX)
    tags=tlv(idx)
    assert tags[0x3f0b]==struct.pack('>II',24,1) and tags[0x3f0d]==struct.pack('>Q',len(e)) and tags[0x3f05]==struct.pack('>I',UNIT+20)
    partitions=[]
    for key in PARTS:
        [[_,pos,_,val]]=get(key)
        assert val[64:80]==OPATOM and struct.unpack_from('>Q',val,8)[0]==pos
        partitions.append(pos)
    [[_,pos,_,rip]]=get(RIP)
    assert struct.unpack('>IQIQIQI',rip)==(0,partitions[0],1,partitions[1],0,partitions[2],len(raw)-pos)
    ff=subprocess.check_output(['ffmpeg','-v','error','-xerror','-i',str(path),'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-'])
    ffinfo=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-of','json',str(path)]))['streams']
    assert len(ffinfo)==1
    ffmeta=ffinfo[0]
    assert (ffmeta['codec_name'],ffmeta['sample_rate'],ffmeta['channels'],ffmeta['time_base'],ffmeta['duration_ts'])==('pcm_s24le','48000',6,'1/48000',TOTAL) or (
            (ffmeta['codec_name'],ffmeta['sample_rate'],ffmeta['channels'])==('pcm_s24le','48000',6) and
            __import__('fractions').Fraction(ffmeta['time_base'])*ffmeta['duration_ts']==__import__('fractions').Fraction(TOTAL,48000))
    assert ff==want
    frames=[]
    for i,x in enumerate(e):
        v=x[3]
        frames.append(dict(edit_unit=i,pcm_sha256=sha(v),bytes=len(v),first_words=[int.from_bytes(v[3*j:3*j+3],'little',signed=True)for j in range(6)],
                           last_words=[int.from_bytes(v[-18+3*j:len(v)-18+3*j+3],'little',signed=True)for j in range(6)]))
    # Retain independent decode, not just a claimed SHA from a writer.
    out=dest.parent/(dest.name+'-ffmpeg.pcm')
    out.write_bytes(ff)
    return dict(file_sha256=sha(raw),data_sha256=sha(ff),asset_uuid=m['asset_uuid'],edit_units=len(e),edit_unit_detail=frames,
                descriptor_sha256=sha(desc),channel_assignment_ul=LABEL.hex(),exact_payload_bytes=len(ff),source_container=sm['container'],
                sdk_version=m['sdk_version'])


def source_race(c,d,base,source):
    path=source/'surround51.wav';raw=path.read_bytes();st=path.stat();bad=bytearray(raw);bad[-1]^=1
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    dest=d/'late-source'
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(path),0x10)>=0
        fired=threading.Event()
        def mutate():
            if select.select([fd],[],[],15)[0]:
                os.read(fd,4096);path.write_bytes(bad);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns));fired.set()
        worker=threading.Thread(target=mutate,daemon=True);worker.start();err=None
        try:c(TOOL,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        worker.join(16);assert fired.is_set() and err and 'full file identity changed' in err,err
        assert not dest.exists() and not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:
        os.close(fd);path.write_bytes(raw);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))


def competing_dest(c,d,base):
    lib=ctypes.CDLL(None,use_errno=True);fd=lib.inotify_init1(0);assert fd>=0
    dest=d/'competitor';fired=threading.Event()
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d),0x100)>=0
        def create():
            if select.select([fd],[],[],15)[0]:
                v=os.read(fd,4096)
                if b'.kimo-recorder-channels-' in v:
                    dest.mkdir();(dest/'sentinel').write_bytes(b'other publisher');fired.set()
        w=threading.Thread(target=create,daemon=True);w.start();err=None
        try:c(TOOL,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        w.join(16)
        assert fired.is_set() and err and ('exist' in err.lower() or 'publish' in err.lower()),err
        assert list(p.name for p in dest.iterdir())==['sentinel'] and (dest/'sentinel').read_bytes()==b'other publisher'
        assert not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:os.close(fd)


def proof(k,d):
    c=k.call
    reels,want=setup(c,d)
    before=c('get_project');no=d/'never'
    base=dict(directory=str(reels['riff']),expected_manifest_sha256=digest(reels['riff']/'manifest.json'),dest_dir=str(no))
    refusals=0
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**args),phrase)
        assert not no.exists() and not list(d.glob('.kimo-recorder-channels-*')) and c('get_project')==before
        refusals+=1
    reject(base|dict(expected_manifest_sha256='0'*64),'manifest SHA256 mismatch')
    for case,phrase in [('bad_count','whole 24fps'),('bad_start','frame-aligned'),('bad_encoding','native PCM24')]:
        reel=reels[case]
        reject(base|dict(directory=str(reel),expected_manifest_sha256=digest(reel/'manifest.json')),phrase)
    reject(base|dict(max_work_mib=31),'32..8192')
    mpath=reels['riff']/'manifest.json'
    wrong=d/'bad-lineage';shutil.copytree(reels['riff'],wrong);m=json.loads(mpath.read_bytes())
    m['cues'][1]['reel_start_sample']+=1;(wrong/'manifest.json').write_text(json.dumps(m),'utf8')
    reject(base|dict(directory=str(wrong),expected_manifest_sha256=digest(wrong/'manifest.json')),'contradictory contiguous cue lineage')
    sdk=os.environ.get('KIMO_ASDCP_BRIDGE')
    if not sdk:
        reject(base,'optional AS-DCP SDK bridge is not configured')
        print(json.dumps(dict(sdk_available=False,refusals=refusals,verified_native_source_bytes=len(want))))
        return dict(sdk_available=False,refusals=refusals,verified_native_source_bytes=len(want))
    bridge=Path(sdk).resolve()
    assert digest(bridge)==os.environ['KIMO_ASDCP_BRIDGE_SHA256']
    p=reels['riff']/'surround51.wav';raw=p.read_bytes();st=p.stat();edited=bytearray(raw);edited[-1]^=1
    p.write_bytes(edited);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base,'full/payload SHA256')
    finally:p.write_bytes(raw);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    def corrupt(name,mutate,phrase):
        target=d/name;shutil.copytree(reels['riff'],target)
        f=target/'surround51.wav';b=bytearray(f.read_bytes());_,at,_=container_chunks(bytes(b))
        mutate(b,at);f.write_bytes(b)
        m=json.loads((target/'manifest.json').read_bytes());o=m['outputs'][1]
        o.update(file_sha256=sha(b),header_sha256=sha(b[:at]),data_sha256=sha(b[at:]))
        (target/'manifest.json').write_text(json.dumps(m),'utf8')
        reject(base|dict(directory=str(target),expected_manifest_sha256=digest(target/'manifest.json')),phrase)
    corrupt('forged-mask',lambda b,at:struct.pack_into('<I',b,40,0x3f),'actual reel native representation')
    corrupt('forged-rate',lambda b,at:struct.pack_into('<I',b,24,96000),'actual reel native representation')
    corrupt('short-data',lambda b,at:b.pop(),'exact bounded regular')
    corrupt('long-data',lambda b,at:b.append(0),'exact bounded regular')
    # An explicitly configured wrong executable digest cannot result in
    # execution or publication. Use a fresh MCP process with altered env.
    prev=os.environ['KIMO_ASDCP_BRIDGE_SHA256'];os.environ['KIMO_ASDCP_BRIDGE_SHA256']='0'*64
    try:
        exe=k.p.args[0]
        with Kimo(exe,timeout=180) as other:
            refused(lambda:other.call(TOOL,**base),'full SHA256')
        refusals+=1
    finally:os.environ['KIMO_ASDCP_BRIDGE_SHA256']=prev
    results={}
    for tag in ('riff','rf64'):
        source=reels[tag];dest=d/f'cinema-{tag}'
        r=c(TOOL,dest_dir=str(dest),directory=str(source),expected_manifest_sha256=digest(source/'manifest.json'))
        results[tag]=inspect(dest,r,source,want,bridge)
        assert c('get_project')==before
    assert results['riff']['data_sha256']==results['rf64']['data_sha256']
    assert results['riff']['asset_uuid']!=results['rf64']['asset_uuid']
    dest=d/'cinema-riff';old={p.name:digest(p) for p in dest.iterdir()}
    refused(lambda:c(TOOL,**(base|dict(dest_dir=str(dest)))),'already exists');refusals+=1
    assert old=={p.name:digest(p) for p in dest.iterdir()}
    race=competing=False
    if os.environ.get('KIMO_VERIFY_CINEMA_RACE')=='1':
        race=source_race(c,d,base,reels['riff']);refusals+=1
        competing=competing_dest(c,d,base);refusals+=1
    assert c('get_project')==before
    result=dict(sdk_available=True,bridge_sha256=digest(bridge),verified_native_source_bytes=len(want),
                verified_mxf_pcm_bytes=sum(v['exact_payload_bytes'] for v in results.values()),frames=TOTAL,
                cases=results,refusals=refusals,late_source_rehash_race=race,competing_destination_preserved=competing,
                original_sources_offline=True,technical_fixture=True)
    print(json.dumps(result));return result


if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-cinema-track-') as td,Kimo(str(exe),timeout=180)as k:
        proof(k,Path(td))

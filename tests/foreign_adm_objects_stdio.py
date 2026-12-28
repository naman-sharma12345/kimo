"""Genuine official foreign ADM graph → native portable mono Kimo project
→ actual W34 re-export. Original technical impulses, never music.
"""
import copy
import importlib.metadata
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

from native_adm_objects_stdio import Kimo, ROOT, SR, ZERO, sha, digest, refused, split, pcm_words
from foreign_adm_object_fixture import COUNT, NAME, PROGRAMME_ID, CONTENT_ID, OBJECTS, metadata, signals, packed, bw64

IMPORT='import_verified_native_adm_objects'
EXPORT='export_verified_native_adm_objects'
START=1937


def inspect_import(dest,r,original,xml,chna,lanes):
    m=json.loads((dest/'object-map.json').read_bytes())
    assert m['schema']=='kimo.foreign-adm-object-map.1'
    assert digest(dest/'object-map.json')==r['object_map_sha256'] and digest(dest/'sound.kimo')==r['project_sha256']==m['project_sha256']
    assert (dest/'original.bw64.wav').read_bytes()==original and sha(original)==m['source_sha256']==r['source_sha256']
    data=split(original)[0][b'data']
    assert m['source_pcm_sha256']==r['source_pcm_sha256']==sha(data)
    assert m['axml_sha256']==sha(xml) and m['chna_sha256']==sha(chna)
    assert (m['source_programme_id'],m['source_content_id'],m['programme_name'])==(PROGRAMME_ID,CONTENT_ID,NAME)
    assert (m['sample_rate'],m['sample_frames'],m['record_start_sample'],m['record_end_exclusive'],m['record_time_reference'])==(SR,COUNT,START,START+COUNT,ZERO+START)
    assert m['record_zero_bwf_time_reference']==ZERO
    assert m['objects']==r['objects'] and m['reexport_request_without_dest_dir']==r['reexport_request_without_dest_dir']
    assert r['source_reverified'] and r['original_byte_exact'] and r['relative_pinned_native_objects'] and r['tracks_initially_muted']
    assert not r['project_changed'] and not r['positions_follow_timeline_edits_automatically']
    assert not r['atmos_certified'] and not r['adm_profile_certified']
    assert not m['source_clock_inferred'] and not m['speaker_rendered'] and m['object_positions_editable_in_map']
    byphysical={o['physical']:o for o in OBJECTS}
    assert [o['physical_track'] for o in m['objects']]==[1,2,3]
    re=m['reexport_request_without_dest_dir']
    assert re['programme_name']==NAME and re['record_start_sample']==START and re['sample_frames']==COUNT and re['record_zero_bwf_time_reference']==str(ZERO)
    project=json.loads((dest/'sound.kimo').read_bytes())
    assert project['name']==NAME
    track_ids=[]
    for i,(o,q) in enumerate(zip(m['objects'],re['objects']),1):
        spec=byphysical[i]
        assert o['object_id']==f'AO_{spec["n"]:04X}' and o['track_uid']==f'ATU_{spec["uid"]:08X}'
        assert o['name']==q['name']==spec['name']
        assert o['native_track_id']==q['track_id']
        expected=[dict(start_sample=a,sample_frames=n,azimuth_deg=az,elevation_deg=el,distance=1) for a,n,az,el in spec['blocks']]
        assert o['position_blocks']==q['blocks']==expected
        wav=dest/o['file'];raw=wav.read_bytes();ch,ds,_=split(raw)
        assert ds is None
        assert struct.unpack('<HHIIHH',ch[b'fmt '])==(1,1,SR,SR*3,3,24)
        assert struct.unpack_from('<QH',ch[b'bext'],338)==(ZERO+START,0)
        assert ch[b'data']==packed(lanes[i-1]) and len(ch[b'data'])==COUNT*3
        assert o['pcm_sha256']==sha(ch[b'data']) and o['file_sha256']==sha(raw) and o['file_bytes']==len(raw)
        track=project['tracks'][i-1];track_ids.append(track['id'])
        assert track['name']==o['name'] and track['id']==o['native_track_id'] and track['muted'] and not track['solo']
        clip=track['clips'][0];assert len(track['clips'])==1
        assert clip['id']==o['native_clip_id'] and clip['name']==o['name']
        assert (round(clip['start']*SR),round(clip['duration']*SR),round(clip['in_point']*SR))==(START,COUNT,0)
        assert clip['audio']['native_pcm_clock']['sha256']==o['file_sha256']
        a=project['assets'][o['asset_id']];assert a['path']==o['file'] and not Path(a['path']).is_absolute()
        pin=project['editorial']['pinned_media'][o['asset_id']];assert pin['sha256']==o['file_sha256']
    return m


def inspect_reexport(dest,r,m,lanes,edited=False):
    actual=json.loads((dest/'manifest.json').read_bytes())
    assert digest(dest/'manifest.json')==r['manifest_sha256']
    data=split((dest/'programme.wav').read_bytes())[0][b'data']
    assert data==packed(v for frame in zip(*lanes) for v in frame)
    assert sha(data)==r['data_sha256']==m['source_pcm_sha256']
    assert [row['physical_track'] for row in actual['objects']]==[1,2,3]
    for i,(row,origin) in enumerate(zip(actual['objects'],m['objects'])):
        assert (row['name'],row['track_id'])==(origin['name'],origin['native_track_id'])
        blocks=copy.deepcopy(origin['position_blocks'])
        if edited and i==0:blocks[2]['azimuth_deg']=-30
        assert row['position_blocks']==blocks
        assert row['source']['track_id']==origin['native_track_id']
    assert actual['record_time_reference']==ZERO+START
    return actual


def official(d,source,reexport,edited,lanes):
    assert importlib.metadata.version('ear')=='2.1.0'
    from ear.fileio import openBw64Adm
    for p in (source,reexport,edited):
        with openBw64Adm(str(p)) as w:
            w.adm.validate();assert (w.channels,w.sampleRate,w.bitdepth)==(3,SR,24)
    reports={}
    for layout,names in (('0+5+0',('M+030','M-030','M+000','LFE1','M+110','M-110')),
                         ('4+5+0',('M+030','M-030','M+000','LFE1','M+110','M-110','U+030','U-030','U+110','U-110'))):
        raw={};files={}
        for label,path,pid in (('foreign',source,PROGRAMME_ID),('reexport',reexport,'APR_1001'),('edited',edited,'APR_1001')):
            out=d/f'{label}-{layout}-ear.wav'
            p=subprocess.run([sys.executable,'-B','-m','ear.cmdline.render_file','--strict','--fail-on-overload','-s',layout,'--programme',pid,str(path),str(out)],check=True,capture_output=True,text=True)
            (d/f'{label}-{layout}-ear.log').write_text(p.stdout+p.stderr,'utf8')
            ch,_,_=split(out.read_bytes());raw[label]=ch[b'data'];files[label]=dict(file_sha256=digest(out),pcm_sha256=sha(raw[label]))
            assert struct.unpack_from('<HHIIHH',ch[b'fmt '])==(1,len(names),SR,SR*len(names)*3,len(names)*3,24)
            assert len(raw[label])==COUNT*len(names)*3
        # Exact independently rendered equivalence after native import,
        # clip split, relocated save/reload, graph ID regeneration, re-export.
        assert raw['foreign']==raw['reexport']
        a=pcm_words(raw['reexport']);b=pcm_words(raw['edited'])
        n=len(names)
        assert max(abs(a[i])for i in range(3,len(a),n))==0
        assert max(abs(b[i])for i in range(3,len(b),n))==0
        changed=[i for i in range(COUNT) if a[i*n:(i+1)*n]!=b[i*n:(i+1)*n]]
        want=[i for i,x in enumerate(lanes[0])if i>=9600 and x]
        assert changed==want, (layout,changed,want)
        if layout=='4+5+0':
            for i in changed:
                assert a[i*n+6]==b[i*n+7]==lanes[0][i]
                assert a[i*n+7]==b[i*n+6]==0
        reports[layout]=dict(files=files,exact_matched_speaker_samples=len(a),edited_changed_sample_addresses=changed,
                             lfe_exact_zero=True,speakers=names)
    return dict(renderer='unmodified official EBU ADM Renderer',version='2.1.0',layouts=reports,
                full_matched_speaker_samples=sum(r['exact_matched_speaker_samples'] for r in reports.values()))


def late_race(c,d,base,src):
    import ctypes,select,threading
    from mcp_client import KimoError
    raw=src.read_bytes();st=src.stat();bad=bytearray(raw);bad[-2]^=1
    lib=ctypes.CDLL(None,use_errno=True)
    fd=lib.inotify_init1(0);assert fd>=0
    dest=d/'late-race'
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(src),0x10)>=0
        fired=threading.Event()
        def mutate():
            if select.select([fd],[],[],15)[0]:
                os.read(fd,4096);src.write_bytes(bad);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns));fired.set()
        w=threading.Thread(target=mutate,daemon=True);w.start();err=None
        try:c(IMPORT,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        w.join(16)
        assert fired.is_set() and err and 'reviewed production recording full SHA256' in err,err
        assert not dest.exists() and not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:
        os.close(fd);src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))


def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25);before=c('get_project')
    xml,chna=metadata(os.environ.get('KIMO_VERIFY_EAR')=='1')
    lanes=signals();raw=bw64(xml,chna,lanes)
    src=d/'official-foreign.bw64.wav';src.write_bytes(raw)
    no=d/'never'
    base=dict(path=str(src),expected_sha256=sha(raw),dest_dir=str(no),record_start_sample=START,record_zero_bwf_time_reference=str(ZERO))
    refusals=0
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(IMPORT,**args),phrase)
        assert not no.exists() and not list(d.glob('.kimo-recorder-channels-*')) and c('get_project')==before
        refusals+=1
    reject(base|dict(expected_sha256='0'*64),'full SHA256')
    reject(base|dict(path='relative.wav'),'absolute source path')
    reject(base|dict(record_zero_bwf_time_reference=str(86400*SR-START-COUNT+1)),'anchor outside day')
    def broken(label,b,phrase):
        p=d/(label+'.wav');p.write_bytes(b)
        reject(base|dict(path=str(p),expected_sha256=sha(b)),phrase)
    b=bytearray(chna);struct.pack_into('<H',b,4,1)
    broken('duplicate-physical',bw64(xml,b),'duplicate/invalid physical column')
    b=bytearray(chna);b[46:58]=b[6:18]
    broken('duplicate-uid',bw64(xml,b),'duplicate/invalid physical column')
    b=bytearray(chna);b[32:43]=b'AP_0003BEEF'
    broken('chna-pack',bw64(xml,b),'CHNA/object pack mismatch')
    b=bytearray(raw);struct.pack_into('<Q',b,36,COUNT+48)
    broken('clock',b,'contradictory ds64')
    b=bytearray(raw);b[0:4]=b'RF64'
    broken('not-bw64',b,'actual BW64')
    broken('audio-truncated',raw[:-1],'ds64 lengths')
    broken('unknown-position',bw64(xml.replace(b'<position coordinate="azimuth">',b'<gain>1</gain><position coordinate="azimuth">',1),chna),'unsupported foreign ADM metadata')
    broken('nonzero-interpolation',bw64(xml.replace(b'interpolationLength="0.00000"',b'interpolationLength="0.00001"',1),chna),'zero interpolation')
    broken('sub-ms-clock',bw64(xml.replace(b'rtime="00:00:00.0"',b'rtime="00:00:00.00001"',1),chna),'exact whole milliseconds')
    broken('unlinked-format',bw64(xml.replace(b'<audioChannelFormatIDRef>AC_00036B2E</audioChannelFormatIDRef>',b'<audioChannelFormatIDRef>AC_0003BEEF</audioChannelFormatIDRef>',1),chna),'dangling/mistyped')
    broken('extra-stream-metadata',bw64(xml.replace(b'</audioStreamFormat>',b'<audioPackFormatIDRef>AP_00036B2E</audioPackFormatIDRef></audioStreamFormat>',1),chna),'unsupported foreign ADM metadata')
    # A reviewed immutable manifest hash is full-content, not stat metadata.
    st=src.stat();b=bytearray(raw);b[-2]^=1;src.write_bytes(b);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base,'full SHA256')
    finally:src.write_bytes(raw);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    dest=d/'portable'
    r=c(IMPORT,**(base|dict(dest_dir=str(dest))))
    assert c('get_project')==before
    m=inspect_import(dest,r,raw,xml,chna,lanes)
    old={p.name:digest(p) for p in dest.iterdir()}
    refused(lambda:c(IMPORT,**(base|dict(dest_dir=str(dest)))),'already exists');refusals+=1
    assert old=={p.name:digest(p) for p in dest.iterdir()}
    race=False
    if os.environ.get('KIMO_VERIFY_ADM_IMPORT_LATE_RACE')=='1':
        race=late_race(c,d,base,src);refusals+=1
    assert c('get_project')==before
    moved=d/'portable-relocated';dest.rename(moved)
    src.rename(d/'source-offline.bw64.wav')
    snapshot=moved/'original.bw64.wav';offline=moved/'original-offline.bw64.wav';snapshot.rename(offline)
    c('load_project',path=str(moved/'sound.kimo'))
    project=c('get_project')
    assert all(t['muted'] and not t['solo'] for t in project['tracks'])
    for obj in m['objects']:c('set_track',track_id=obj['native_track_id'],muted=False)
    # Reorder the actual project tracks and split one clip at a native
    # sample address; object IDs are deliberately not track indices.
    c('set_track',track_id=m['objects'][2]['native_track_id'],index=0)
    c('split_clip',clip_id=m['objects'][0]['native_clip_id'],at=(START+7200)/SR)
    saved=moved/'edited-session.kimo';c('save_project',path=str(saved))
    c('new_project');c('load_project',path=str(saved))
    p=c('get_project')
    assert p['tracks'][0]['id']==m['objects'][2]['native_track_id']
    assert len(next(t['clips'] for t in p['tracks'] if t['id']==m['objects'][0]['native_track_id']))==2
    args=m['reexport_request_without_dest_dir']
    re=d/'native-roundtrip';a=c(EXPORT,dest_dir=str(re),**args)
    assert c('get_project')==p
    restored=inspect_reexport(re,a,m,lanes)
    assert restored['data_sha256']==sha(split(raw)[0][b'data'])
    edited_request=copy.deepcopy(args);edited_request['objects'][0]['blocks'][2]['azimuth_deg']=-30
    edited=d/'native-position-edit';b=c(EXPORT,dest_dir=str(edited),**edited_request)
    changed=inspect_reexport(edited,b,m,lanes,True)
    assert changed['data_sha256']==restored['data_sha256'] and changed['axml_sha256']!=restored['axml_sha256'] and c('get_project')==p
    # Only the byte-exact preserved foreign snapshot and exported BW64s
    # are fed to EAR; no engine input/project files are used by renderer.
    external=None
    if os.environ.get('KIMO_VERIFY_EAR')=='1':
        external=official(d,offline,re/'programme.wav',edited/'programme.wav',lanes)
    result=dict(source_file_sha256=sha(raw),source_data_sha256=m['source_pcm_sha256'],
                mono_payload_bytes=COUNT*3*3,roundtrip_payload_bytes=COUNT*3*3,
                position_edit_payload_bytes=COUNT*3*3,object_count=3,frames=COUNT,refusals=refusals,
                late_source_rehash_race=race,source_original_offline=True,portable_relocated=True,clip_split_native=True,
                reordered_tracks=True,render_ear=external,roundtrip_file_sha256=restored['file_sha256'],
                edited_file_sha256=changed['file_sha256'],original_metadata_author='official EBU EAR 2.1.0',
                independent_nonmusical_technical_fixture=True)
    print(json.dumps(result));return result


if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-foreign-adm-') as td,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(td))

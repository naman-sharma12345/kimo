"""Actual native open-standard PCM24 BW64 ADM point objects.

Technical impulses, no music. Independent exact source FIR/sample words,
ds64, CHNA, XML graph and rational clock oracle. Optional actual official
EBU EAR 2.1.0 renders the exported file to BS.2051 5.1 and 4+5+0.
"""
import copy
from fractions import Fraction
import importlib.metadata
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

from native_sound_bed_reel_stdio import Kimo, ROOT, SR, ZERO, sha, digest, refused, kernel, mono, clip

TOOL='export_verified_native_adm_objects'
START=1479
COUNT=14400
NS='urn:ebu:metadata-schema:ebuCore_2015'
PROGRAMME='Point test <&> "height"'
LABELS=('Centre 96 kHz Ω','Upper right & rear','Moving left <right>')
ORDER=(1,2,0)
MOVES=((0,4800,30,0),(4800,4800,-30,0),(9600,4800,30,30))


def block(start,count,az,el):
    return dict(start_sample=start,sample_frames=count,azimuth_deg=az,elevation_deg=el,distance=1)


def code(x):
    n=x*8388608
    return math.floor(n+.5) if n>=0 else math.ceil(n-.5)


def pcm_words(b,width=3):
    return [int.from_bytes(b[i:i+width],'little',signed=True) for i in range(0,len(b),width)]


def packed(words):
    return b''.join(v.to_bytes(3,'little',signed=True) for v in words)


def setup(c,d):
    c('new_project',width=64,height=64,fps=25)
    vals=[];paths=[];tracks=[];expected=[]
    # Moving object comprises two native edits separated by a genuine 200
    # sample record gap. Impulses straddle both held position boundaries.
    edits=[(0,6200,128),(6400,COUNT-6400,8100)]
    pulse={1000:1543210,4799:923456,4800:-867543,5600:765432,7000:1234567,9599:712345,9600:-823456,11000:1674321}
    a=[0]*16400
    for record,n,off in edits:
        for i,x in pulse.items():
            if record<=i<record+n:a[off+i-record]=x
    vals.append(a)
    v=[0]*(513+COUNT*2+257)
    assert len(v)%2==0
    for i,x in ((2000,5000000),(5200,-3400000),(9200,4200000),(13200,-2900000)):
        v[513+2*i]=x
    vals.append(v)
    rear=[0]*(COUNT+256)
    for i,x in ((3000,543210),(8500,-654321),(12500,765432)):
        rear[128+i]=x
    vals.append(rear)
    rates=(48000,96000,48000)
    for i,(arr,rate) in enumerate(zip(vals,rates)):
        p=d/f'object-source-{i}-{rate}.wav'
        mono(p,arr,rate);paths.append(p)
        aid=c('import_media',path=str(p))['asset_id'];c('pin_original_media',asset_ids=[aid])
        if i==0:
            tid=None
            for rec,n,off in edits:
                q=clip(c,aid,START+rec,n,off,rate,tid)
                tid=q['track_id']
            tracks.append(tid)
            expected.append([pulse.get(j,0) if not 6200<=j<6400 else 0 for j in range(COUNT)])
        elif i==1:
            tracks.append(clip(c,aid,START,COUNT,513,rate)['track_id'])
            h=kernel()
            def fir(center):
                w=v[center-128:center+129]
                if all(a+b==2*v[center] for a,b in zip(w[:128],reversed(w[129:]))):return v[center]/8388608
                return math.fsum(a/8388608*b for a,b in zip(w,h))
            expected.append([code(fir(i)) for i in range(513,513+COUNT*2,2)])
        else:
            tracks.append(clip(c,aid,START,COUNT,128,rate)['track_id'])
            expected.append(rear[128:128+COUNT])
    objects=[
        dict(track_id=tracks[1],name=LABELS[0],blocks=[block(0,COUNT,0,0)]),
        dict(track_id=tracks[2],name=LABELS[1],blocks=[block(0,COUNT,-110,30)]),
        dict(track_id=tracks[0],name=LABELS[2],blocks=[block(*b) for b in MOVES]),
    ]
    return paths,objects,[expected[i] for i in ORDER]


def split(raw):
    assert raw[8:12]==b'WAVE' and raw[:4] in (b'BW64',b'RIFF',b'RF64')
    pos=12;out={};ds=None;at=None
    if raw[:4] in (b'BW64',b'RF64'):
        assert struct.unpack_from('<I',raw,4)[0]==0xffffffff
        assert raw[12:16]==b'ds64' and struct.unpack_from('<I',raw,16)[0]==28
        ds=struct.unpack_from('<QQQI',raw,20)
        assert ds[0]+8==len(raw) and ds[3]==0;pos=48
    else:assert struct.unpack_from('<I',raw,4)[0]+8==len(raw)
    while pos<len(raw):
        tag,n=raw[pos:pos+4],struct.unpack_from('<I',raw,pos+4)[0]
        assert tag not in out
        if tag==b'data':
            at=pos+8
            if ds:
                assert n==0xffffffff;n=ds[1]
        out[tag]=raw[pos+8:pos+8+n]
        if n%2:assert raw[pos+8+n]==0
        pos+=8+n+n%2
    assert pos==len(raw) and at is not None
    return out,ds,at


def samples(text):
    h,m,s=text.split(':')
    f=int(h)*3600+int(m)*60+Fraction(s)
    n=f*SR
    assert n.denominator==1
    return int(n)


def inspect(d,r,objects,lanes):
    m=json.loads((d/'manifest.json').read_bytes())
    assert digest(d/'manifest.json')==r['manifest_sha256']
    assert m['schema']=='kimo.native-adm-objects.1' and m['container']=='BW64' and m['encoding']=='pcm24'
    assert (m['sample_frames'],m['sample_rate'],m['record_start_sample'],m['record_end_exclusive'],m['record_time_reference'],m['record_zero_bwf_time_reference'])==(COUNT,SR,START,START+COUNT,ZERO+START,ZERO)
    assert m['programme_name']==PROGRAMME and m['object_count']==len(objects)==r['object_count']
    assert m['objects']==r['objects'] and r['actual_adm_graph_verified'] and r['source_reverified']
    assert not r['speaker_rendered'] and not r['project_changed'] and not r['atmos_certified'] and not r['adm_profile_certified']
    raw=(d/'programme.wav').read_bytes();chunks,ds,at=split(raw)
    data=chunks[b'data'];chna=chunks[b'chna'];xml=chunks[b'axml'];nc=len(lanes)
    assert raw[:4]==b'BW64' and list(chunks)==[b'fmt ',b'chna',b'axml',b'data']
    assert ds==(len(raw)-8,len(data),COUNT,0)
    guid=bytes.fromhex('0100000000001000800000aa00389b71')
    assert struct.unpack('<HHIIHHHHI16s',chunks[b'fmt '])==(0xfffe,nc,SR,SR*nc*3,nc*3,24,22,24,0,guid)
    want=packed([v for row in zip(*lanes) for v in row])
    assert len(data)==COUNT*nc*3 and data==want
    assert (m['file_bytes'],m['data_bytes'])==(len(raw),len(data))
    for key,b in (('data_sha256',data),('header_sha256',raw[:at]),('file_sha256',raw),('chna_sha256',chna),('axml_sha256',xml)):
        assert m[key]==r[key]==sha(b)
    assert len(chna)==4+40*nc and struct.unpack_from('<HH',chna)==(nc,nc)
    ns={'a':NS}
    root=ET.fromstring(xml);ext=root.find('a:coreMetadata/a:format/a:audioFormatExtended',ns)
    assert ext.attrib['version']=='ITU-R_BS.2076-1'
    programme=ext.find('a:audioProgramme',ns);content=ext.find('a:audioContent',ns)
    assert programme.attrib['audioProgrammeName']==content.attrib['audioContentName']==PROGRAMME
    assert samples(programme.attrib['start'])==0 and samples(programme.attrib['end'])==COUNT
    assert programme.findtext('a:audioContentIDRef',namespaces=ns)==content.attrib['audioContentID']
    def find(tag,key,value):
        e=ext.findall(f'a:{tag}[@{key}="{value}"]',ns);assert len(e)==1
        return e[0]
    ids=set();block_total=0
    for i,(o,meta) in enumerate(zip(objects,m['objects'])):
        idx,uid,track,pack=struct.unpack_from('<H12s14s11sx',chna,4+40*i)
        assert chna[4+40*i+39]==0
        uid=uid.decode();track=track.decode();pack=pack.decode()
        assert idx==meta['physical_track']==i+1
        assert (uid,track,pack)==(meta['track_uid'],meta['track_format_id'],meta['pack_format_id'])
        uid_node=find('audioTrackUID','UID',uid)
        assert uid_node.attrib['bitDepth']=='24' and uid_node.attrib['sampleRate']=='48000'
        assert uid_node.findtext('a:audioPackFormatIDRef',namespaces=ns)==pack
        assert uid_node.findtext('a:audioTrackFormatIDRef',namespaces=ns)==track
        obj_id=content.findall('a:audioObjectIDRef',ns)[i].text
        obj=find('audioObject','audioObjectID',obj_id)
        assert obj_id==meta['object_id'] and obj.attrib['audioObjectName']==o['name']==meta['name']
        assert obj.findtext('a:audioTrackUIDRef',namespaces=ns)==uid and obj.findtext('a:audioPackFormatIDRef',namespaces=ns)==pack
        assert (samples(obj.attrib['start']),samples(obj.attrib['duration']))==(0,COUNT)
        pn=find('audioPackFormat','audioPackFormatID',pack)
        chan=pn.findtext('a:audioChannelFormatIDRef',namespaces=ns)
        cn=find('audioChannelFormat','audioChannelFormatID',chan)
        assert cn.attrib['typeDefinition']==pn.attrib['typeDefinition']=='Objects'
        assert cn.attrib['typeLabel']==pn.attrib['typeLabel']=='0003'
        tn=find('audioTrackFormat','audioTrackFormatID',track)
        stream=tn.findtext('a:audioStreamFormatIDRef',namespaces=ns)
        sn=find('audioStreamFormat','audioStreamFormatID',stream)
        assert sn.findtext('a:audioTrackFormatIDRef',namespaces=ns)==track and sn.findtext('a:audioChannelFormatIDRef',namespaces=ns)==chan
        assert tn.attrib['formatDefinition']==sn.attrib['formatDefinition']=='PCM'
        assert (chan,stream)==(meta['channel_format_id'],meta['stream_format_id'])
        bs=cn.findall('a:audioBlockFormat',ns)
        assert len(bs)==len(o['blocks'])
        for b,w in zip(bs,o['blocks']):
            assert (samples(b.attrib['rtime']),samples(b.attrib['duration']))==(w['start_sample'],w['sample_frames'])
            assert {p.attrib['coordinate']:float(p.text) for p in b.findall('a:position',ns)}==dict(azimuth=w['azimuth_deg'],elevation=w['elevation_deg'],distance=w['distance'])
            jump=b.find('a:jumpPosition',ns)
            assert jump.text=='1' and Fraction(jump.attrib['interpolationLength'])==0
            ids.add(b.attrib['audioBlockFormatID'])
            block_total+=1
        ids.update((obj_id,pack,chan,stream,track,uid))
        assert meta['track_id']==o['track_id'] and meta['position_blocks']==o['blocks']
        assert meta['sample_absolute_peak']==max(map(abs,lanes[i]))/8388608
        assert meta['source']['track_id']==o['track_id'] and 'routes' not in meta['source']
    assert len(ids)==nc*6+block_total
    return dict(payload_bytes=len(data),metadata_bytes=len(xml)+len(chna),object_count=nc,block_count=block_total,
                file_sha256=m['file_sha256'],data_sha256=m['data_sha256'],axml_sha256=m['axml_sha256'],chna_sha256=m['chna_sha256'])


def official_render(d,source,lanes):
    # EAR is a proof dependency only; run the official CLI unmodified.
    version=importlib.metadata.version('ear')
    assert version=='2.1.0',version
    from ear.fileio import openBw64Adm
    with openBw64Adm(str(source)) as f:
        f.adm.validate()
        assert (f.channels,f.sampleRate,f.bitdepth)==(3,SR,24)
        assert len(f.adm.audioObjects)==3
        assert len(f.chna.audioIDs)==3
    outputs={}
    for layout,names in (
        ('0+5+0',('M+030','M-030','M+000','LFE1','M+110','M-110')),
        ('4+5+0',('M+030','M-030','M+000','LFE1','M+110','M-110','U+030','U-030','U+110','U-110')),
    ):
        path=d/(layout+'-ear-render.wav')
        cmd=[sys.executable,'-B','-m','ear.cmdline.render_file','--strict','--fail-on-overload','-s',layout,'--programme','APR_1001',str(source),str(path)]
        p=subprocess.run(cmd,check=True,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        (d/(layout+'-ear.log')).write_text(p.stdout+p.stderr,'utf8')
        chunks,_,_=split(path.read_bytes())
        fmt=chunks[b'fmt ']
        assert struct.unpack_from('<HHIIHH',fmt)==(1,len(names),SR,SR*len(names)*3,len(names)*3,24)
        raw=chunks[b'data'];rows=pcm_words(raw);assert len(rows)==COUNT*len(names)
        actual=[rows[i::len(names)] for i in range(len(names))]
        want=[[0]*COUNT for _ in names]
        # C object is exact over entire export, elevation anchors only valid
        # in the immersive layout. The horizontal impulses do not overlap
        # the distinct height pulses, so flat monitor can also be checked.
        want[2]=lanes[0][:]
        heights=[]
        for n in range(COUNT):
            if n<4800:want[0][n]+=lanes[2][n]
            elif n<9600:want[1][n]+=lanes[2][n]
            elif layout=='4+5+0':want[6][n]+=lanes[2][n]
            elif lanes[2][n]:heights.append(n)
            if layout=='4+5+0':want[9][n]+=lanes[1][n]
            elif lanes[1][n]:heights.append(n)
        height_set=set(heights)
        maximum=max(abs(a-b) for channel,w in zip(actual,want) for n,(a,b) in enumerate(zip(channel,w)) if n not in height_set)
        # EAR integer encoder truncates native PCM to integer; allow a
        # one/two LSB numerical roundoff, not speaker/timing drift.
        assert maximum<=2,(layout,maximum)
        assert max(map(abs,actual[3]))==0
        if layout=='0+5+0':
            assert heights and all(sum(actual[ch][n]**2 for ch in range(len(names)))>0 for n in heights)
        anchors={}
        for n,label in ((1000,'M+030'),(4799,'M+030'),(4800,'M-030'),(9599,'M-030')):
            anchors[str(n)]=dict(speaker=label,word=actual[names.index(label)][n],source_word=lanes[2][n])
        if layout=='4+5+0':
            for n,label,source_lane in ((9600,'U+030',2),(11000,'U+030',2),(3000,'U-110',1)):
                anchors[str(n)]=dict(speaker=label,word=actual[names.index(label)][n],source_word=lanes[source_lane][n])
        outputs[layout]=dict(file_sha256=digest(path),frames=COUNT,speakers=names,maximum_anchor_pcm24_error=maximum,
                             checked_speaker_samples=(COUNT-len(height_set))*len(names),anchors=anchors,
                             lfe_peak=0,pcm_payload_sha256=sha(raw),unanchored_height_samples=len(height_set))
    return dict(renderer='EBU ADM Renderer',version=version,dependencies={n:importlib.metadata.version(n) for n in ('numpy','scipy','attrs','lxml','ruamel.yaml')},outputs=outputs)


def late_race(c,d,base,path):
    import ctypes,select,threading
    from mcp_client import KimoError
    # Wait until the private output stage is actually created, which is
    # after the native pinned source plan has loaded immutable source bytes.
    raw=path.read_bytes();st=path.stat();bad=bytearray(raw);bad[-1]^=1
    lib=ctypes.CDLL(None,use_errno=True)
    dest=d/'late-race'
    fd=lib.inotify_init1(0);assert fd>=0
    try:
        assert lib.inotify_add_watch(fd,os.fsencode(d),0x100)>=0
        fired=threading.Event()
        def mutate():
            if select.select([fd],[],[],15)[0]:
                events=os.read(fd,4096)
                if b'.kimo-recorder-channels-' in events:
                    path.write_bytes(bad);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns));fired.set()
        w=threading.Thread(target=mutate,daemon=True);w.start();err=None
        try:c(TOOL,**(base|dict(dest_dir=str(dest))))
        except KimoError as e:err=str(e)
        w.join(16)
        assert fired.is_set() and err and 'reviewed production recording full SHA256' in err,err
        assert not dest.exists() and not list(d.glob('.kimo-recorder-channels-*'))
        return True
    finally:
        os.close(fd);path.write_bytes(raw);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))


def proof(k,d):
    c=k.call
    paths,objects,lanes=setup(c,d)
    before=c('get_project')
    no=d/'never'
    base=dict(dest_dir=str(no),programme_name=PROGRAMME,record_start_sample=START,
              record_zero_bwf_time_reference=str(ZERO),sample_frames=COUNT,objects=objects)
    refusals=0
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**args),phrase)
        assert not no.exists() and not list(d.glob('.kimo-recorder-channels-*')) and c('get_project')==before
        refusals+=1
    reject(base|dict(sample_frames=COUNT-1),'whole milliseconds')
    reject(base|dict(programme_name='invalid\u0001name'),'bounded programme name')
    reject(base|dict(record_zero_bwf_time_reference=str(86400*SR-START-COUNT+1)),'record clock outside')
    def alter(fn,phrase):
        q=copy.deepcopy(objects);fn(q);reject(base|dict(objects=q),phrase)
    alter(lambda q:q[1].update(track_id=q[0]['track_id']),'distinct')
    alter(lambda q:q[1].update(name=q[0]['name']),'distinct')
    alter(lambda q:q[2]['blocks'][1].update(start_sample=4801),'contiguous')
    alter(lambda q:q[2]['blocks'][0].update(sample_frames=4752),'contiguous')
    alter(lambda q:q[2]['blocks'].pop(),'exactly fill')
    alter(lambda q:q[2]['blocks'][0].update(elevation_deg=91),'point-position')
    alter(lambda q:q[2]['blocks'][0].update(azimuth_deg=-181),'point-position')
    alter(lambda q:q[2]['blocks'][0].update(distance=0),'point-position')
    alter(lambda q:q[0].update(track_id='unrecognized'),'unknown top-level track')
    # Explicit reviewed source, but altered same-size bytes with original
    # mtime. A full source certificate must still refuse it.
    p=paths[0];raw=p.read_bytes();st=p.stat();bad=bytearray(raw);bad[-1]^=1
    p.write_bytes(bad);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:
        from mcp_client import KimoError
        try:c(TOOL,**base)
        except KimoError as e:assert 'sha256' in str(e).lower() or 'pin' in str(e).lower(),str(e)
        else:raise AssertionError('accepted stale source')
        assert c('get_project')==before and not no.exists()
        refusals+=1
    finally:p.write_bytes(raw);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    dest=d/'native-adm'
    r=c(TOOL,**(base|dict(dest_dir=str(dest))))
    metrics=inspect(dest,r,objects,lanes)
    old={p.name:digest(p) for p in dest.iterdir()}
    refused(lambda:c(TOOL,**(base|dict(dest_dir=str(dest)))),'already exists');refusals+=1
    assert old=={p.name:digest(p) for p in dest.iterdir()}
    race=False
    if os.environ.get('KIMO_VERIFY_ADM_LATE_RACE')=='1':
        race=late_race(c,d,base,paths[0]);refusals+=1
    assert c('get_project')==before
    # EAR has no access to source project data or source WAVs while
    # independently rendering; only actual exported BW64 travels.
    for p in paths:p.rename(p.with_suffix('.offline'))
    external=None
    if os.environ.get('KIMO_VERIFY_EAR')=='1':
        external=official_render(d,dest/'programme.wav',lanes)
    metrics.update(frames=COUNT,refusals=refusals,late_source_rehash_race=race,ear=external,technical_fixture=True)
    print(json.dumps(metrics))
    return metrics


if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-native-adm-') as td,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(td))

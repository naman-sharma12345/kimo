"""Independent actual native cue assembly oracle, contiguous record/BWF
clocks, byte-preserving RIFF and RF64, and whole-reel intersample peaks.
All inputs original deterministic nonmusical technical PCM."""
import json,math,os,shutil,struct,subprocess,tempfile
from pathlib import Path
from native_sound_bed_qc_stdio import (
    independent_peak,almost,db,chunks,mono,clip,SR,ZERO,LAYOUTS,route,sha,digest,Kimo,refused,ROOT,kernel)
TOOL='assemble_verified_native_sound_bed_reel'
EXPORT='export_native_sound_bed_package'
QC='inspect_native_sound_bed_package'
START=1479
COUNTS=[1023,2051,1311]
TOTAL=sum(COUNTS)
A=7000000
GAINS=[
 [[1,0],[0,0,1,1,0,0],[0,0,1,1,0,1,0,0]],
 [[0,1],[.5,-.25,0,0,1,-1],[.5,-.25,0,0,1,0,-.75,.5]]]

def cue_ref(p):return dict(directory=str(p),expected_manifest_sha256=digest(p/'manifest.json'))
def container_chunks(raw):
    assert raw[:4] in (b'RIFF',b'RF64') and raw[8:12]==b'WAVE'
    p=12;ds=None;parts={}
    if raw[:4]==b'RF64':
        assert struct.unpack_from('<I',raw,4)[0]==0xffffffff
        assert raw[12:16]==b'ds64' and struct.unpack_from('<I',raw,16)[0]==28
        ds=struct.unpack_from('<QQQI',raw,20)
        assert ds[0]+8==len(raw) and ds[3]==0;p=48
    else:assert struct.unpack_from('<I',raw,4)[0]+8==len(raw)
    start=None
    while p<len(raw):
        tag,n=raw[p:p+4],struct.unpack_from('<I',raw,p+4)[0]
        assert tag not in parts
        if tag==b'data':
            start=p+8
            if ds:
                assert n==0xffffffff;n=ds[1]
        parts[tag]=raw[p+8:p+8+n];p+=8+n+n%2
    assert p==len(raw) and start is not None
    return parts,start,ds
def expected(lanes,idx,enc):
    width=3 if enc=='pcm24' else 4;nc=len(LAYOUTS[idx][2]);b=bytearray()
    for i in range(TOTAL):
        for ch in range(nc):
            x=0.
            for line,gain in zip(lanes,GAINS):x+=line[i]*gain[idx][ch]
            if width==4:b.extend(struct.pack('<f',x))
            else:
                assert -1<=x<=8388607/8388608
                v=math.floor(x*8388608+.5) if x>=0 else math.ceil(x*8388608-.5)
                b.extend(v.to_bytes(3,'little',signed=True))
    return bytes(b)

def oracle(dest,result,cues,enc,kind,lanes):
    manifest=json.loads((dest/'manifest.json').read_bytes());assert digest(dest/'manifest.json')==result['manifest_sha256']
    assert manifest['schema']=='kimo.native-production-bed-reel.1'
    assert (manifest['container'],manifest['encoding'],manifest['sample_frames'],manifest['record_start_sample'],manifest['record_end_exclusive'],
            manifest['bwf_time_reference'],manifest['record_zero_bwf_time_reference'])==(kind,enc,TOTAL,START,START+TOTAL,ZERO+START,ZERO)
    assert result['exact_concatenation_verified'] and result['continuous_whole_reel_estimator'] and result['all_cues_reverified'] and not result['project_changed']
    assert not result['loudness_certified'] and not manifest['source_project_replayed']
    assert manifest['outputs']==result['outputs'] and result['cue_count']==len(cues)==len(manifest['cues'])==3
    assert len(result['outputs'])==len(LAYOUTS)
    assert [o['layout'] for o in result['outputs']]==[item[0] for item in LAYOUTS]
    running=0
    for i,(cue,row,n) in enumerate(zip(cues,manifest['cues'],COUNTS)):
        m=json.loads((cue/'manifest.json').read_bytes())
        assert (row['cue_index'],row['manifest_schema'],row['expected_manifest_sha256'],row['record_start_sample'],row['reel_start_sample'],row['sample_frames'],row['bwf_time_reference'])==(
            i,m['schema'],digest(cue/'manifest.json'),START+running,running,n,ZERO+START+running)
        assert row['outputs']==[dict(layout=o['layout'],file_sha256=o['file_sha256'],data_sha256=o['data_sha256']) for o in m['outputs']]
        running+=n
    verified=0;maxerr=0.;pairs=0;peaks=[]
    width=3 if enc=='pcm24' else 4
    for idx,(o,(name,fflayout,speakers,mask)) in enumerate(zip(result['outputs'],LAYOUTS)):
        nc=len(speakers);file=dest/o['file'];raw=file.read_bytes();p,at,ds=container_chunks(raw);data=p[b'data']
        assert o['file']==name+'.wav' and o['encoding']==enc
        assert o['container']==kind and (raw[:4]==b'RF64')==(kind=='RF64')
        if ds:assert ds==(len(raw)-8,len(data),TOTAL,0)
        guid=bytes.fromhex(('01' if width==3 else '03')+'00000000001000800000aa00389b71')
        assert struct.unpack('<HHIIHHHHI16s',p[b'fmt '])==(0xfffe,nc,SR,SR*nc*width,nc*width,8*width,22,8*width,mask,guid)
        assert struct.unpack_from('<QH',p[b'bext'],338)==(ZERO+START,0)
        assert (b'fact' in p)==(enc=='float32')
        if enc=='float32':assert struct.unpack('<I',p[b'fact'])==(TOTAL,)
        assert (o['data_bytes'],o['file_bytes'],o['file_sha256'],o['header_sha256'],o['data_sha256'])==(len(data),len(raw),sha(raw),sha(raw[:at]),sha(data))
        assert (o['sample_frames'],o['sample_rate'],o['bwf_time_reference'],o['channel_mask'])==(TOTAL,SR,ZERO+START,mask)
        exact_cues=b''.join(chunks((q/o['file']).read_bytes())[0][b'data'] for q in cues)
        codec='s24le' if width==3 else 'f32le'
        ff=subprocess.check_output(['ffmpeg','-v','error','-i',str(file),'-map','0:a:0','-c:a','pcm_'+codec,'-f',codec,'-'])
        ffinfo=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-of','json',str(file)]))['streams'][0]
        assert (ffinfo['channels'],ffinfo['channel_layout'],ffinfo['duration_ts'],ffinfo['sample_rate'])==(nc,fflayout,TOTAL,'48000')
        assert data==exact_cues==expected(lanes,idx,enc)==ff
        words=([int.from_bytes(data[i:i+3],'little',signed=True)/8388608 for i in range(0,len(data),3)] if width==3 else [x[0] for x in struct.iter_unpack('<f',data)])
        channels=[words[i::nc] for i in range(nc)];means=[math.fsum(x)/TOTAL for x in channels];m2=[math.fsum((v-m)**2 for v in x) for x,m in zip(channels,means)]
        assert [q['speaker'] for q in o['speakers']]==speakers
        trues=[]
        for i,(ch,row) in enumerate(zip(channels,o['speakers'])):
            peak=independent_peak(ch);trues.append(peak);maxerr=max(maxerr,almost(row['estimated_true_peak_linear'],peak))
            almost(row['estimated_true_peak_dbtp'],db(peak));assert row['sample_peak_linear']==max(map(abs,ch))
            almost(row['mean_dc_linear'],means[i]);almost(row['rms_linear'],math.sqrt(math.fsum(v*v for v in ch)/TOTAL))
            assert row['digital_zero_samples']==sum(v==0 for v in ch) and row['over_unity_samples']==sum(abs(v)>1 for v in ch)
            if speakers[i]=='LFE':
                offset=0;separate=[]
                for n in COUNTS:separate.append(independent_peak(ch[offset:offset+n]));offset+=n
                assert peak>max(separate)*1.2 and peak>1.,(peak,separate)
                if enc=='pcm24':assert max(separate)<1.
                peaks.append(dict(layout=name,speaker='LFE',whole_peak=peak,separate_ceiling=max(separate)))
        for row,(i,j) in zip(o['pairs'],[(i,j) for i in range(nc) for j in range(i+1,nc)]):
            assert (row['first'],row['second'])==(speakers[i],speakers[j])
            cov=math.fsum((x-means[i])*(y-means[j]) for x,y in zip(channels[i],channels[j]))
            almost(row['centered_correlation'],cov/math.sqrt(m2[i]*m2[j]) if m2[i]>0 and m2[j]>0 else None);pairs+=1
        assert len(o['pairs'])==nc*(nc-1)//2
        almost(o['estimated_true_peak_linear'],max(trues));verified+=len(data)
    return dict(bytes=verified,peak_error=maxerr,pairs=pairs,junction_peaks=peaks)

def late_race(c,d,cues):
    # Actual first input member changes only after its copy handle closes.
    # A later live final rehash must reject before publishing any outputs.
    import ctypes,select,threading
    from mcp_client import KimoError
    copycue=d/'race-cue';shutil.copytree(cues[0],copycue)
    args=dict(dest_dir=str(d/'race-reel'),cues=[cue_ref(copycue)]+[cue_ref(p) for p in cues[1:]],container='rf64')
    wav=copycue/'stereo.wav';b=wav.read_bytes();st=wav.stat();changed=bytearray(b);changed[-1]^=1
    lib=ctypes.CDLL(None,use_errno=True)
    for attempt in range(3):
        fd=lib.inotify_init1(0);assert fd>=0
        try:
            assert lib.inotify_add_watch(fd,os.fsencode(wav),0x10)>=0
            fired=threading.Event()
            def mutate():
                if select.select([fd],[],[],15)[0]:
                    os.read(fd,4096);wav.write_bytes(changed);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns));fired.set()
            worker=threading.Thread(target=mutate,daemon=True);worker.start();err=None
            try:c(TOOL,**args)
            except KimoError as e:err=str(e)
            worker.join(16);assert not worker.is_alive()
            if fired.is_set() and err and 'reviewed production recording full SHA256' in err:
                assert not Path(args['dest_dir']).exists() and not list(d.glob('.kimo-recorder-channels-*'))
                return True
            assert not Path(args['dest_dir']).exists(),'late mutation was too late to exercise rehash'
        finally:
            os.close(fd);wav.write_bytes(b);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    raise AssertionError('post-copy cue mutation did not exercise final digest rejection')

def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25)
    first=[128,513];rates=[48000,96000]
    va=[0]*(TOTAL+513) # even number: native RIFF data needs its physical pad
    assert len(va)%2==0
    # Each individual cue contains only one large impulse; contiguous native
    # record samples on opposite sides of the join form a 4x intersample
    # overshoot. Resetting FIR per cue would incorrectly pass a 0 dBTP gate.
    join=first[0]+COUNTS[0]
    va[join-1]=A;va[join]=A;va[first[0]+TOTAL-19]=-A//3
    vb=[(i*12331+357)%1278311-639155 for i in range(11002)]
    paths=[d/'boundary-48.wav',d/'alternate-96.wav'];mono(paths[0],va,SR);mono(paths[1],vb,96000)
    ids=[c('import_media',path=str(p))['asset_id'] for p in paths];c('pin_original_media',asset_ids=ids)
    cs=[clip(c,ai,START,TOTAL,off,rate) for ai,off,rate in zip(ids,first,rates)];tracks=[x['track_id'] for x in cs]
    routes=[route(t,g) for t,g in zip(tracks,GAINS)]
    h=kernel()
    def fir(center):
        w=vb[center-128:center+129]
        if all(a+b==2*vb[center] for a,b in zip(w[:128],reversed(w[129:]))):return vb[center]/8388608
        return math.fsum(x/8388608*y for x,y in zip(w,h))
    lanes=[[v/8388608 for v in va[first[0]:first[0]+TOTAL]],[fir(i) for i in range(first[1],first[1]+2*TOTAL,2)]]
    pc=[];fc=[];running=0
    for i,n in enumerate(COUNTS):
        p=d/f'cue-pcm-{i}';pc.append(p)
        args=dict(dest_dir=str(p),record_start_sample=START+running,sample_frames=n,record_zero_bwf_time_reference=str(ZERO),encoding='pcm24',routes=routes)
        # A neutral v2 cue mixes with the reviewed v1 packages without
        # reinterpreting their identical native representation.
        if i==1:args['clip_envelopes']='native_sample_v1'
        c(EXPORT,**args);running+=n
    c('set_audio',clip_id=cs[0]['clip_id'],volume=1.25)
    hot=[[v*1.25 for v in lanes[0]],lanes[1]]
    running=0
    for i,n in enumerate(COUNTS):
        p=d/f'cue-float-{i}';fc.append(p)
        c(EXPORT,dest_dir=str(p),record_start_sample=START+running,sample_frames=n,record_zero_bwf_time_reference=str(ZERO),
          encoding='float32',routes=routes,clip_envelopes='native_sample_v1');running+=n
    requirements=[dict(layout='surround71',max_true_peak_dbtp=0,required_signal=['LFE'])]
    individual_lfe=[]
    for i,p in enumerate(pc):
        # The existing W31 cue QC genuinely accepts each with 0 dBTP
        # ceiling, yet their whole reel will correctly reject.
        q=c(QC,**cue_ref(p),requirements=requirements);assert q['outputs'][2]['estimated_true_peak_dbtp']<0
        individual_lfe.append(next(row['estimated_true_peak_dbtp'] for row in q['outputs'][2]['speakers'] if row['speaker']=='LFE'))
    for p in paths:p.rename(p.with_suffix('.offline'))
    before=c('get_project');refusals=0
    no=d/'never'
    base=dict(dest_dir=str(no),cues=[cue_ref(p) for p in pc],container='auto')
    def reject(args,phrase):
        nonlocal refusals
        refused(lambda:c(TOOL,**args),phrase)
        assert not no.exists() and not list(d.glob('.kimo-recorder-channels-*')) and c('get_project')==before
        refusals+=1
    reject(base|dict(requirements=requirements),'true peak exceeds')
    reject(base|dict(cues=[cue_ref(pc[1]),cue_ref(pc[0]),cue_ref(pc[2])]),'contiguous in supplied order')
    reject(base|dict(cues=[cue_ref(pc[0]),cue_ref(pc[2])]),'contiguous in supplied order')
    reject(base|dict(cues=[cue_ref(pc[0]),cue_ref(fc[1]),cue_ref(pc[2])]),'identical encoding')
    reject(base|dict(cues=[cue_ref(pc[0]),cue_ref(pc[0]),cue_ref(pc[2])]),'duplicate cue directory')
    reject(base|dict(cues=[cue_ref(pc[0])|dict(expected_manifest_sha256='0'*64),cue_ref(pc[1])]),'manifest SHA256 mismatch')
    reject(base|dict(max_output_mib=15),'max_output_mib')
    reject(base|dict(requirements=[dict(layout='stereo',required_signal=['LFE'])]),'distinct exact named speaker')
    c('set_limits',max_samples=max(COUNTS)*16+100)
    try:reject(base,'aggregate sample budget')
    finally:c('set_limits',max_samples=None)
    # Same-stat stale cue and freshly reviewed contradictory origin/mask,
    # including actual bytes and header digest on the forged valid-looking file.
    wav=pc[1]/'stereo.wav';b=wav.read_bytes();st=wav.stat();edited=bytearray(b);edited[-5]^=1;wav.write_bytes(edited);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base,'actual full/payload SHA256')
    finally:wav.write_bytes(b);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    def wrong(tag,modify,phrase):
        target=d/tag;shutil.copytree(pc[1],target);p=target/'manifest.json';m=json.loads(p.read_bytes());modify(target,m)
        p.write_text(json.dumps(m),'utf8')
        reject(base|dict(cues=[cue_ref(pc[0]),cue_ref(target),cue_ref(pc[2])]),phrase)
    def origin(_,m):
        m['record_zero_bwf_time_reference']+=1;m['record_start_sample']-=1;m['record_end_exclusive']-=1
    wrong('fresh-wrong-origin',origin,'same exact record and BWF origin')
    wrong('overlapping-cue',lambda _,m:(m.update(record_start_sample=m['record_start_sample']-1,record_end_exclusive=m['record_end_exclusive']-1,record_zero_bwf_time_reference=m['record_zero_bwf_time_reference']+1)),'contiguous')
    def mask(p,m):
        o=m['outputs'][2];f=p/o['file'];raw=bytearray(f.read_bytes());_,at=chunks(bytes(raw));raw[40:44]=struct.pack('<I',0x33f)
        f.write_bytes(raw);o['header_sha256']=sha(raw[:at]);o['file_sha256']=sha(raw)
    wrong('fresh-wrong-mask',mask,'actual WAVEFORMATEXTENSIBLE')
    wrong('fresh-lying-peak',lambda _,m:m['outputs'][0]['sample_absolute_peaks'].__setitem__(0,.1),'actual stored sample metrics')
    saved={}
    results=[]
    for label,cues,enc,container,kind,w in [('riff-pcm',pc,'pcm24','riff','RIFF',lanes),
                                           ('rf64-pcm',pc,'pcm24','rf64','RF64',lanes),
                                           ('riff-float',fc,'float32','riff','RIFF',hot),
                                           ('rf64-float',fc,'float32','rf64','RF64',hot)]:
        path=d/label
        r=c(TOOL,dest_dir=str(path),cues=[cue_ref(p) for p in cues],container=container,max_output_mib=64)
        results.append(oracle(path,r,cues,enc,kind,w));saved[label]=dict(result=r,path=path)
        assert c('get_project')==before
    dest=saved['riff-pcm']['path'];originals={p.name:digest(p) for p in dest.iterdir()}
    refused(lambda:c(TOOL,**(base|dict(dest_dir=str(dest)))),'already exists');refusals+=1
    assert originals=={p.name:digest(p) for p in dest.iterdir()}
    # Auto chooses RIFF for these small actual masters. Forced RF64 proof
    # checks real wire-format/decoder, not a mocked >4GiB payload.
    auto=d/'auto';r=c(TOOL,dest_dir=str(auto),cues=[cue_ref(p) for p in pc]);assert r['container']=='RIFF'
    assert [x['file_sha256'] for x in r['outputs']]==[x['file_sha256'] for x in saved['riff-pcm']['result']['outputs']]
    # Switching only the wire container cannot change any sample word.
    for suffix in ('pcm','float'):
        assert ([x['data_sha256'] for x in saved['riff-'+suffix]['result']['outputs']] ==
                [x['data_sha256'] for x in saved['rf64-'+suffix]['result']['outputs']])
    race=False
    if os.environ.get('KIMO_VERIFY_REEL_LATE_RACE')=='1':
        race=late_race(c,d,pc);refusals+=int(race)
    assert c('get_project')==before
    out=dict(verified_payload_bytes=sum(x['bytes'] for x in results),reel_frames=TOTAL,input_cues=3,containers=['RIFF','RF64'],
             measured_named_pairs=sum(x['pairs'] for x in results),maximum_peak_linear_error=max(x['peak_error'] for x in results),
             pcm24_boundary=results[0]['junction_peaks'],float32_boundary=results[2]['junction_peaks'],
             pcm24_individual_lfe_dbtp=individual_lfe,
             cases={label:dict(manifest_sha256=info['result']['manifest_sha256'],outcomes=result)
                    for (label,info),result in zip(saved.items(),results)},
             late_input_rehash_race=race,all_original_sources_offline=True,refusals=refusals,actual_rf64_small_files=True)
    print(json.dumps(out));return out

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-native-reel-') as t,Kimo(str(exe),timeout=180) as k:proof(k,Path(t))

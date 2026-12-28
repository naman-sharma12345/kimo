"""Independent actual stereo/5.1(side)/7.1 BWF QC against verified
native exports: 4x reconstruction, full PCM words and named moments.
Fixtures are deterministic technical signals, not music/subjective sound."""
import copy, hashlib, json, math, os, shutil, struct, subprocess, tempfile
from pathlib import Path
from native_sound_envelope_stdio import mono,clip,shape,key_gain
from native_sound_bed_stdio import LAYOUTS,route,SR,ZERO,sha,Kimo,refused,ROOT
from native_pcm_clock_stdio import kernel

TOOL='inspect_native_sound_bed_package'
EXPORT='export_native_sound_bed_package'
COUNT=4096;START=617
PHASE=[
 [14,90,-161,272,-487,1125,7964,-838,390,-218,122,-68],
 [-239,240,-424,730,-1364,3810,6388,-1641,832,-477,271,-155],
 [-155,271,-477,832,-1641,6388,3810,-1364,730,-424,240,-239],
 [-68,122,-218,390,-838,7964,1125,-487,272,-161,90,14]]
# Named independent channels: LFE carries actual intersample-only overs,
# BL and BR are distinct and SL is explicitly silent.
MATRIX=[
 [[1,-1],[.5,-.5,0,1,0,0],[.5,-.5,0,1,0,0,0,0]],
 [[0,0],[0,0,0,0,0,0],[0,0,0,0,1,0,0,0]],
 [[0,0],[0,0,1,0,0,0],[0,0,1,0,0,0,0,-.5]],
 [[0,0],[0,0,0,0,0,1],[0,0,0,0,0,1,0,0]]]

def digest(path):return sha(path.read_bytes())
def chunks(b):
    assert b[:4]==b'RIFF' and b[8:12]==b'WAVE' and struct.unpack_from('<I',b,4)[0]+8==len(b)
    pos=12;parts={};start=None
    while pos<len(b):
        tag=bytes(b[pos:pos+4]);n=struct.unpack_from('<I',b,pos+4)[0];assert tag not in parts
        parts[tag]=b[pos+8:pos+8+n]
        if tag==b'data':start=pos+8
        pos+=8+n+n%2
    assert pos==len(b) and start is not None
    return parts,start
def independent_peak(words,include_tail=True):
    end=len(words)+(11 if include_tail else 0)
    def at(t):return words[t] if 0<=t<len(words) else 0.
    return max(max(map(abs,words)),max(abs(math.fsum(at(n-j)*coef for j,coef in enumerate(p))/8192)
              for n in range(end) for p in PHASE))
def db(x):return 20*math.log10(x) if x>0 else None
def almost(a,b,rel=2e-12):
    if a is None or b is None:assert a is b,(a,b);return 0.
    e=abs(a-b);assert e<=rel*max(1.,abs(b)),(a,b,e)
    return e
def inspect(c,directory,expected,requirements=None):
    kw=dict(directory=str(directory),expected_manifest_sha256=expected)
    if requirements is not None:kw['requirements']=requirements
    state=c('get_project');r=c(TOOL,**kw)
    assert state==c('get_project') and r['read_only'] and r['reviewed_bytes_reverified'] and not r['source_project_replayed'] and not r['loudness_certified']
    return r
def oracle(folder,r,lanes,encoding):
    m=json.loads((folder/'manifest.json').read_bytes())
    assert r['manifest_schema']==m['schema']
    assert (r['sample_frames'],r['sample_rate'],r['bwf_time_reference'],r['manifest_sha256'])==(COUNT,SR,ZERO+START,digest(folder/'manifest.json'))
    total=0;momerr=peakerr=peakdberr=pairerr=0.;details={};distinct=0
    for j,(row,manifest,layout) in enumerate(zip(r['outputs'],m['outputs'],LAYOUTS)):
        name,ff_layout,names,mask=layout
        assert (row['layout'],row['channel_mask'],row['file'],row['encoding'])==(name,mask,name+'.wav',encoding)
        actual=(folder/row['file']).read_bytes();p,at=chunks(actual);raw=p[b'data'];width=3 if encoding=='pcm24' else 4;nc=len(names)
        # Derive word expectations afresh from pinned input mono values and
        # authored gains, not from the returned QC numbers or wave header.
        expected=bytearray()
        for t in range(COUNT):
            for ch in range(nc):
                x=sum(lanes[i][t]*MATRIX[i][j][ch] for i in range(len(lanes)))
                if width==4:expected.extend(struct.pack('<f',x))
                else:
                    assert -1<=x<=8388607/8388608
                    n=math.floor(x*8388608+.5) if x>=0 else math.ceil(x*8388608-.5)
                    expected.extend(n.to_bytes(3,'little',signed=True))
        codec='s24le' if width==3 else 'f32le'
        ff=subprocess.check_output(['ffmpeg','-v','error','-i',str(folder/row['file']),'-map','0:a:0','-c:a','pcm_'+codec,'-f',codec,'-'])
        assert ff==raw==expected
        ffinfo=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-of','json',str(folder/row['file'])]))['streams'][0]
        assert (ffinfo['channels'],ffinfo['channel_layout'],ffinfo['duration_ts'],ffinfo['sample_rate'])==(nc,ff_layout,COUNT,'48000')
        assert (row['file_bytes'],row['file_sha256'],row['header_sha256'],row['data_sha256'],row['data_bytes'])==(len(actual),sha(actual),sha(actual[:at]),sha(raw),len(raw))
        assert row['file_sha256']==manifest['file_sha256']
        assert struct.unpack_from('<I',p[b'fmt '],20)[0]==mask and struct.unpack_from('<Q',p[b'bext'],338)[0]==ZERO+START
        if encoding=='pcm24':
            ints=[int.from_bytes(raw[i:i+3],'little',signed=True) for i in range(0,len(raw),3)]
            samples=[x/8388608 for x in ints]
        else:samples=[x[0] for x in struct.iter_unpack('<f',raw)]
        channels=[samples[i::nc] for i in range(nc)]
        means=[math.fsum(x)/COUNT for x in channels]
        m2=[math.fsum((v-m)**2 for v in x) for x,m in zip(channels,means)]
        trues=[]
        assert [q['speaker'] for q in row['speakers']]==names
        for i,(speaker,x) in enumerate(zip(row['speakers'],channels)):
            rms=math.sqrt(math.fsum(v*v for v in x)/COUNT);abspeak=max(map(abs,x))
            tp=independent_peak(x);trues.append(tp)
            momerr=max(momerr,almost(speaker['mean_dc_linear'],means[i]),almost(speaker['rms_linear'],rms))
            peakerr=max(peakerr,almost(speaker['estimated_true_peak_linear'],tp));peakdberr=max(peakdberr,almost(speaker['estimated_true_peak_dbtp'],db(tp)))
            assert speaker['sample_peak_linear']==abspeak;almost(speaker['sample_peak_dbfs'],db(abspeak))
            assert speaker['digital_zero_samples']==sum(v==0 for v in x)
            assert speaker['digital_silence']==all(v==0 for v in x)
            assert speaker['over_unity_samples']==sum(abs(v)>1 for v in x)
            assert speaker['pcm24_rail_samples']==(sum(v in (-8388608,8388607) for v in ints[i::nc]) if width==3 else None)
            if names[i]=='LFE':assert tp>abspeak*1.15,(tp,abspeak)
            if names[i]=='BR':
                # Last two same-sign rail words demand FIR tail completion.
                tail=independent_peak(x,False);assert tp>tail+.05,(tp,tail)
                details['BR_tail_peak']=tp;details['BR_no_tail_peak']=tail
        assert len(row['pairs'])==nc*(nc-1)//2
        for reported,(i,k) in zip(row['pairs'],[(i,k) for i in range(nc) for k in range(i+1,nc)]):
            assert (reported['first'],reported['second'])==(names[i],names[k])
            cov=math.fsum((x-means[i])*(y-means[k]) for x,y in zip(channels[i],channels[k]))
            want=cov/math.sqrt(m2[i]*m2[k]) if m2[i]>0 and m2[k]>0 else None
            pairerr=max(pairerr,almost(reported['centered_correlation'],want));distinct+=1
        almost(row['estimated_true_peak_linear'],max(trues));almost(row['estimated_true_peak_dbtp'],db(max(trues)))
        details[name]={'peaks':trues,'samples':[max(map(abs,x)) for x in channels]}
        total+=len(raw)
    return dict(bytes=total,moment_error=momerr,peak_error=peakerr,peak_db_error=peakdberr,pair_error=pairerr,pairs=distinct,details=details)

def late_race(c,folder,d):
    """Opt-in Linux actual closed-handle race: mutate stereo only after
    its independent measuring handle closes, while later layouts are read.
    Must fail at final second digest, not initial stat/metadata inspection."""
    import ctypes,select,threading
    from mcp_client import KimoError
    root=d/'late-rehash-race';shutil.copytree(folder,root)
    wav=root/'stereo.wav';original=wav.read_bytes();st=wav.stat();changed=bytearray(original);changed[-1]^=1
    want=digest(root/'manifest.json');lib=ctypes.CDLL(None,use_errno=True)
    for attempt in range(3):
        fd=lib.inotify_init1(0);assert fd>=0
        try:
            assert lib.inotify_add_watch(fd,os.fsencode(wav),0x10)>=0
            event=threading.Event()
            def mutate_after_close():
                if select.select([fd],[],[],15)[0]:
                    os.read(fd,4096)
                    wav.write_bytes(changed);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns));event.set()
            t=threading.Thread(target=mutate_after_close,daemon=True);t.start()
            err=None
            try:c(TOOL,directory=str(root),expected_manifest_sha256=want)
            except KimoError as e:err=str(e)
            t.join(16);assert not t.is_alive()
            if event.is_set() and err and 'reviewed production recording full SHA256' in err:
                return True
            # A worker may have been descheduled until after the entire QC
            # call; repeat rather than misclassify that as a race refusal.
        finally:
            os.close(fd);wav.write_bytes(original);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    raise AssertionError('late post-measurement source mutation did not exercise final full member rehash')

def proof(k,d):
    c=k.call;c('new_project',width=64,height=64,fps=25)
    # Technical near-Nyquist square quadrature sample pattern, one arbitrary
    # 96k odd-phase recorder channel, DC constant, and rail/tail probes.
    A=5300000
    srcA=[A if i%4<2 else -A for i in range(COUNT+512)]
    srcB=[((i*13331+193)%1373111-686555) for i in range(10002)]
    srcC=[262144]*(COUNT+512)
    srcD=[0]*(COUNT+512)
    first=[128,513,128,128];rates=[48000,96000,48000,48000]
    srcD[first[3]+100]=-8388608;srcD[first[3]+400]=8388607
    srcD[first[3]+COUNT-2:first[3]+COUNT]=[8388607,8388607]
    src=[srcA,srcB,srcC,srcD];paths=[d/f'word-source-{i}.wav' for i in range(4)]
    for p,v,r in zip(paths,src,rates):mono(p,v,r)
    ai=[c('import_media',path=str(p))['asset_id'] for p in paths];c('pin_original_media',asset_ids=ai)
    clips=[clip(c,a,START,COUNT,off,rate) for a,off,rate in zip(ai,first,rates)];tracks=[q['track_id'] for q in clips]
    routes=[route(t,g) for t,g in zip(tracks,MATRIX)]
    h=kernel();lanes=[]
    for i,v in enumerate(src):
        off=first[i]
        if rates[i]==SR:lanes.append([x/8388608 for x in v[off:off+COUNT]])
        else:
            def sample(center):
                w=v[center-128:center+129]
                if all(a+b==2*v[center] for a,b in zip(w[:128],reversed(w[129:]))):return v[center]/8388608
                return math.fsum(x/8388608*y for x,y in zip(w,h))
            lanes.append([sample(pos) for pos in range(off,off+2*COUNT,2)])
    args=dict(record_start_sample=START,sample_frames=COUNT,record_zero_bwf_time_reference=str(ZERO),routes=routes,encoding='pcm24')
    nominal=d/'nominal';c(EXPORT,dest_dir=str(nominal),**args)
    req=[dict(layout='stereo',max_true_peak_dbtp=6,required_signal=['FL','FR']),
         dict(layout='surround51',max_true_peak_dbtp=6,required_silent=['SL'],required_signal=['LFE','SR']),
         dict(layout='surround71',max_true_peak_dbtp=6,required_silent=['SL'],required_signal=['LFE','BL','BR','SR'])]
    r=inspect(c,nominal,digest(nominal/'manifest.json'),req);nom=oracle(nominal,r,lanes,'pcm24')
    assert r['manifest_schema']=='kimo.native-production-bed.1'
    # Native W30 envelope package: early/late smooth fades, a volume key,
    # distinct actual over-unity float channels and preserved end-clock tail.
    cid=clips[0]['clip_id'];c('set_audio',clip_id=cid,fade_in=177/SR,fade_out=289/SR,fade_curve='smooth',volume=1)
    keys=[(100,.95,'linear'),(1500,1.2,'hold'),(3200,.8,'linear')]
    for t,g,e in keys:c('set_audio_volume_key',clip_id=cid,time=t/SR,value=g,ease=e)
    c('set_audio',clip_id=clips[3]['clip_id'],volume=2.)
    hot=[x.copy() for x in lanes]
    hot[0]=[x*(key_gain(t,keys,1)*shape(t,177,'smooth')*shape(COUNT-t,289,'smooth')) for t,x in enumerate(lanes[0])]
    hot[3]=[x*2 for x in lanes[3]]
    f32=d/'float';c(EXPORT,dest_dir=str(f32),**(args|dict(encoding='float32',clip_envelopes='native_sample_v1')))
    r2=inspect(c,f32,digest(f32/'manifest.json'),[q|dict(max_true_peak_dbtp=12) for q in req])
    assert r2['manifest_schema']=='kimo.native-production-bed.2'
    flt=oracle(f32,r2,hot,'float32')
    before=c('get_project');refusals=0
    for p in paths:p.rename(p.with_suffix('.offline'))
    # This delivery QC is not source replay and remains available with all
    # production sources deliberately offline.
    assert inspect(c,nominal,digest(nominal/'manifest.json'))['outputs']==r['outputs']
    def reject(folder,phrase,options=None):
        nonlocal refusals
        options=options or {};before=c('get_project');state={x.name:digest(x) for x in folder.iterdir() if x.is_file()}
        refused(lambda:c(TOOL,**(dict(directory=str(folder),expected_manifest_sha256=digest(folder/'manifest.json'))|options)),phrase)
        assert c('get_project')==before and state=={x.name:digest(x) for x in folder.iterdir() if x.is_file()};refusals+=1
    reject(nominal,'manifest SHA256 mismatch',dict(expected_manifest_sha256='0'*64))
    reject(nominal,'true peak exceeds',dict(requirements=[dict(layout='surround71',max_true_peak_dbtp=-1)]))
    reject(nominal,'silence/signal',dict(requirements=[dict(layout='surround51',required_signal=['SL'])]))
    reject(nominal,'silence/signal',dict(requirements=[dict(layout='surround71',required_silent=['BR'])]))
    reject(nominal,'distinct exact named speaker',dict(requirements=[dict(layout='stereo',required_signal=['FL'],required_silent=['FL'])]))
    reject(nominal,'distinct exact named speaker',dict(requirements=[dict(layout='surround51',required_signal=['BR'])]))
    reject(nominal,'duplicate, invalid',dict(requirements=[dict(layout='stereo',max_true_peak_dbtp=6)]*2))
    reject(nominal,'duplicate, invalid',dict(requirements=[dict(layout='stereo')]))
    # Stale same-stat member, even after warm successful measurement, and
    # reviewed fresh lies about stored metrics/clock/header/data semantics.
    wav=nominal/'stereo.wav';b=wav.read_bytes();st=wav.stat();edited=bytearray(b);edited[-1]^=1
    wav.write_bytes(edited);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(nominal,'full file/payload SHA256')
    finally:wav.write_bytes(b);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    def forge(tag,folder,mutation,phrase):
        target=d/tag;shutil.copytree(folder,target)
        p=target/'manifest.json';m=json.loads(p.read_bytes());mutation(m,target)
        p.write_text(json.dumps(m),'utf8');reject(target,phrase)
    forge('bad-name',nominal,lambda m,_:m['outputs'][2].update(file='../nominal/surround71.wav'),'canonical member/layout')
    forge('wrong-speakers',nominal,lambda m,_:m['outputs'][2]['speakers'].reverse(),'canonical member/layout')
    forge('lying-peak',nominal,lambda m,_:m['outputs'][1]['sample_absolute_peaks'].__setitem__(3,0.1),'sample peaks/over-unity counts')
    forge('lying-over',f32,lambda m,_:m['outputs'][2]['samples_over_unity'].__setitem__(5,0),'sample peaks/over-unity counts')
    forge('wrong-clock',nominal,lambda m,_:m.update(bwf_time_reference=0),'manifest/record clock')
    forge('wrong-loudness',nominal,lambda m,_:m.update(loudness_certified=True),'reviewed native bed manifest')
    def modify(m,where,offset,payload,index=2):
        q=m['outputs'][index];p=where/q['file'];b=bytearray(p.read_bytes());_,at=chunks(b)
        b[offset:offset+len(payload)]=payload;p.write_bytes(b)
        q['file_sha256']=sha(b);q['header_sha256']=sha(b[:at]);q['data_sha256']=sha(b[at:])
    forge('fresh-wrong-mask',nominal,lambda m,d:modify(m,d,40,struct.pack('<I',0x33f)),'actual WAVEFORMATEXTENSIBLE')
    forge('fresh-wrong-bwf',nominal,lambda m,d:modify(m,d,68+338,struct.pack('<Q',ZERO+START+1)),'actual BWF')
    forge('fresh-wrong-fact',f32,lambda m,d:modify(m,d,678,struct.pack('<I',COUNT-1)),'actual FLOAT32 fact')
    forge('fresh-invalid-float',f32,lambda m,d:modify(m,d,690,struct.pack('<f',float('nan'))),'nonfinite actual')
    forge('fresh-wrong-hash',nominal,lambda m,_:m['outputs'][0].update(data_sha256='1'*64),'full file/payload SHA256')
    forge('fresh-wrong-header-sha',nominal,lambda m,_:m['outputs'][0].update(header_sha256='2'*64),'header SHA256')
    def add_trailing(m,where):
        q=m['outputs'][0];f=where/q['file'];b=f.read_bytes()+b'\0';f.write_bytes(b);q['file_sha256']=sha(b)
    forge('trailing-undisclosed-byte',nominal,add_trailing,'actual file size differs')
    target=d/'alias';shutil.copytree(nominal,target);dst=target/'surround71.wav'
    try:
        dst.unlink();dst.symlink_to(nominal/'surround71.wav')
    except (OSError,NotImplementedError):pass
    else:reject(target,'bounded regular')
    race=False
    if os.environ.get('KIMO_VERIFY_BED_LATE_RACE')=='1':
        race=late_race(c,nominal,d);refusals+=int(race)
    assert inspect(c,nominal,digest(nominal/'manifest.json'))['outputs']==r['outputs'] and c('get_project')==before
    result=dict(verified_actual_payload_bytes=nom['bytes']+flt['bytes'],layouts=3,named_pairs_per_package=nom['pairs'],
                maximum_moment_absolute_error=max(nom['moment_error'],flt['moment_error']),
                maximum_peak_linear_absolute_error=max(nom['peak_error'],flt['peak_error']),
                maximum_peak_dbtp_absolute_error=max(nom['peak_db_error'],flt['peak_db_error']),
                maximum_correlation_absolute_error=max(nom['pair_error'],flt['pair_error']),
                pcm24=nom['details'],float32=flt['details'],source_offline_recheck=True,late_member_rehash_race=race,refusals=refusals,
                no_loudness_certification=True)
    (d/'qc-nominal.json').write_text(json.dumps(r,indent=2));(d/'qc-float.json').write_text(json.dumps(r2,indent=2))
    print(json.dumps(result));return result

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-native-bed-qc-') as t,Kimo(str(exe),timeout=180) as k:proof(k,Path(t))

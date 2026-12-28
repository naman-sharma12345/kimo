"""Native W28 guide matchback to three actual WAVEFORMATEXTENSIBLE beds.
All input is original nonmusical test signal. The independent scalar oracle
uses original polyphonic words, not Kimo's extracted ISOs or stereo samples.
"""
import copy, json, math, os, struct, subprocess, tempfile
from pathlib import Path
from production_guide_matchback_stdio import inputs, build_guide, binding, TAKES, EDITS, END, BEFORE, AFTER
from production_channel_expansion_stdio import physical_words
from production_bwf_stdio import sha
from native_pcm_clock_stdio import kernel
from surround_master_stdio import Kimo, refused, ROOT

SR = 48000
ZERO = 172800000  # independently chosen record time origin: 01:00:00
LAYOUTS = [('stereo', 'stereo', ['FL','FR'], 3),
           ('surround51', '5.1(side)', ['FL','FR','FC','LFE','SL','SR'], 0x60f),
           ('surround71', '7.1', ['FL','FR','FC','LFE','BL','BR','SL','SR'], 0x63f)]
GAINS = [[[1, -.25], [0, .125, 1, 0, -.5, 0], [0, -.125, 1, 0, .75, 0, 0, -.5]],
         [[.25, .75], [.5, -.25, 0, 0, 0, 1], [.5, .25, 0, 0, 0, -1, .75, 0]]]
CMD = 'export_native_sound_bed_package'


def route(t, gains):
    return dict(track_id=t, **{name:dict(zip(spk, row)) for (name, _, spk, _),row in zip(LAYOUTS,gains)})


def independent(data):
    h = kernel()
    lanes = [[0.]*END for _ in range(2)]
    for lane in range(2):
        for take, first, record, count in EDITS:
            t = TAKES[take]
            raw = physical_words(data[take]['raw'], t['lanes'][lane])
            src = [int.from_bytes(raw[i:i+3],'little',signed=True)/8388608 for i in range(0,len(raw),3)]
            center = t['offset'] + first
            if t['rate'] == SR:
                signal = src[center:center+count]
            else:
                assert center>=128 and center+2*(count-1)+128<len(src)
                # Independently normalized, two-sided factorial Kaiser; one
                # fsum per native phase, no f32 or -3 dB stereo intermediate.
                def fir(k):
                    # Mathematical special case, proven from exact integer
                    # words: for a symmetric unit-DC kernel every mirror
                    # pair cancels about center. No approximate half-LSB
                    # ties from independently rounded transcendentals.
                    window=src[k-128:k+129]
                    if all(a+b==2*src[k] for a,b in zip(window[:128],reversed(window[129:]))):
                        return src[k]
                    return math.fsum(a*b for a,b in zip(h,window))
                signal = [fir(k) for k in range(center,center+2*count,2)]
            lanes[lane][record:record+count]=signal
    return lanes


def inspect_file(path, report, layout, encoding, start, count, expected, time):
    name, ffname, speakers, mask = LAYOUTS[layout]
    whole=path.read_bytes()
    assert whole[:4]==b'RIFF' and whole[8:12]==b'WAVE' and len(whole)==8+struct.unpack_from('<I',whole,4)[0]
    q=12; chunks={}; offset=None
    while q<len(whole):
        tag=whole[q:q+4]; n=struct.unpack_from('<I',whole,q+4)[0]; assert tag not in chunks
        chunks[tag]=whole[q+8:q+8+n]
        if tag==b'data':offset=q+8
        q+=8+n+(n%2)
    assert q==len(whole) and offset is not None and len(chunks[b'bext'])==602
    width=3 if encoding=='pcm24' else 4; ch=len(speakers); guid=bytes.fromhex(('01' if width==3 else '03')+'00000000001000800000aa00389b71')
    assert struct.unpack('<HHIIHHHHI16s',chunks[b'fmt '])==(65534,ch,SR,SR*ch*width,ch*width,width*8,22,width*8,mask,guid)
    assert struct.unpack_from('<Q',chunks[b'bext'],338)[0]==time and chunks[b'bext'][256:260]==b'Kimo'
    assert (b'fact' in chunks)==(width==4)
    if width==4:assert struct.unpack('<I',chunks[b'fact'])==(count,)
    actual=chunks[b'data']; assert len(actual)==count*ch*width==report['data_bytes']
    assert (report['speakers'],report['channel_mask'],report['bwf_time_reference'],report['sample_frames'])==(speakers,mask,time,count)
    assert (report['data_sha256'],report['header_sha256'],report['file_sha256'])==(sha(actual),sha(whole[:offset]),sha(whole))
    fmt='s24le' if width==3 else 'f32le'
    ff=subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_'+fmt,'-f',fmt,'-'])
    stream=json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-of','json',str(path)]))['streams'][0]
    assert (ff,stream['channels'],stream['channel_layout'],stream['sample_rate'],stream['duration_ts'])==(actual,ch,ffname,'48000',count)
    assert ff==expected, f"{name} {encoding} differs from independent native-word and FIR oracle"
    values=([int.from_bytes(ff[i:i+3],'little',signed=True)/8388608 for i in range(0,len(ff),3)]
            if width==3 else struct.unpack('<'+'f'*(len(ff)//4),ff))
    assert [max(map(abs,values[i::ch])) for i in range(ch)]==report['sample_absolute_peaks']
    assert [sum(abs(v)>1 for v in values[i::ch]) for i in range(ch)]==report['samples_over_unity']
    return ff


def expected_bytes(lanes, gains, layout, encoding, start, count):
    n=len(LAYOUTS[layout][2]);out=bytearray()
    for i in range(start,start+count):
        for j in range(n):
            # The empty output bus starts at positive digital zero. Explicitly
            # multiplying two negative lanes by 0 must not author -0 silence.
            x=0.0+lanes[0][i]*gains[0][layout][j]+lanes[1][i]*gains[1][layout][j]
            if encoding=='float32':out.extend(struct.pack('<f',x))
            else:
                assert -1<=x<=8388607/8388608
                v=math.floor(x*8388608+.5) if x>=0 else math.ceil(x*8388608-.5)
                out.extend(v.to_bytes(3,'little',signed=True))
    return bytes(out)


def proof(k, d):
    c=k.call
    data=inputs(d);aids,tid,_=build_guide(c,data);turn=d/'editable'
    c('conform_production_sound_guide',guide_track_id=tid,takes=[binding(x,a) for x,a in zip(data,aids)],handle_before=BEFORE,handle_after=AFTER,dest_dir=str(turn))
    manifest=json.loads((turn/'matchback-map.json').read_text())
    trids=[x['track_id'] for x in manifest['takes'][0]['channels']]
    c('load_project',path=str(turn/'sound.kimo'))
    args=dict(record_start_sample=0,sample_frames=END,record_zero_bwf_time_reference=str(ZERO),encoding='pcm24',routes=[route(t,g) for t,g in zip(trids,GAINS)])
    refusals=0
    def reject(q, phrase):
        nonlocal refusals
        no=d/'never'; before=c('get_project')
        refused(lambda:c(CMD,dest_dir=str(no),**q),phrase)
        assert not no.exists() and c('get_project')==before and not list(d.glob('.kimo-recorder-channels-*')); refusals+=1
    reject(args,'unmuted')
    for t in trids:c('set_track',track_id=t,muted=False)
    lanes=independent(data)
    # Primary expected values come from the original sources now offline.
    for v in data:
        v['source'].rename(v['source'].with_suffix('.offline'))
        v['guide'].rename(v['guide'].with_suffix('.offline'))
    for take in manifest['takes']:
        for field in ['original_wav','guide_wav']:(turn/take[field]).rename((turn/take[field]).with_suffix('.offline'))
    baseline=c('get_project')
    result={}; verified=0
    def render(label,encoding,start,count,gains,reverse=False,zero=ZERO):
        nonlocal verified
        dest=d/label; routes=[route(t,g) for t,g in zip(trids,gains)]
        r=c(CMD,dest_dir=str(dest),**(args|dict(record_start_sample=start,sample_frames=count,record_zero_bwf_time_reference=str(zero),encoding=encoding,routes=routes[::-1] if reverse else routes)))
        assert r['source_reverified'] and not r['project_changed'] and c('get_project')==baseline
        raw=(dest/'manifest.json').read_bytes(); assert sha(raw)==r['manifest_sha256'];m=json.loads(raw)
        assert m['schema']=='kimo.native-production-bed.1' and m['outputs']==r['outputs'] and m['tracks'][0]['track_id']<m['tracks'][1]['track_id']
        assert not m['routing_inferred'] and not m['atmos'] and not m['loudness_certified']
        for track in m['tracks']:
            assert len(track['edits'])==5
            for e in track['edits']:
                a=e['evaluated']
                if a:
                    step=e['source_rate']//SR;lo=max(e['record_start_sample'],start);hi=min(e['record_end_exclusive'],start+count)
                    center=e['source_in_sample']+(lo-e['record_start_sample'])*step;radius=128 if step==2 else 0
                    assert (a['record_start_sample'],a['record_end_exclusive'],a['source_support_start'],a['source_support_end_exclusive'])==(lo,hi,center-radius,center+(hi-lo-1)*step+radius+1)
                    assert 0<=a['source_support_start']<a['source_support_end_exclusive']<=e['source_frames']
        outputs=[]
        for j,row in enumerate(m['outputs']):
            expect=expected_bytes(lanes,gains,j,encoding,start,count)
            outputs.append(inspect_file(dest/row['file'],row,j,encoding,start,count,expect,zero+start));verified+=len(expect)
        result[label]=dict(sample_frames=count,sha256=[v['file_sha256'] for v in m['outputs']],peaks=[v['sample_absolute_peaks'] for v in m['outputs']])
        return outputs
    pcm=render('pcm-full','pcm24',0,END,GAINS)
    # Actual 96k symmetric word neighborhood -> exact -2689 native code.
    # Applied SL gain -0.5 must quantize +1344.5 to +1345, never +1344.
    assert lanes[0][98]*8388608 == -2689
    at=(98*6+4)*3;assert int.from_bytes(pcm[1][at:at+3],'little',signed=True)==1345
    render('float-full','float32',0,END,GAINS)
    assert lanes[0][607]*8388608 == -2103
    at=(607*6+4)*3;assert int.from_bytes(pcm[1][at:at+3],'little',signed=True)==1052
    start,count=151,4877
    cut=render('pcm-crop','pcm24',start,count,GAINS,True)
    for j,b in enumerate(cut):
        stride=3*len(LAYOUTS[j][2]);assert b==pcm[j][start*stride:(start+count)*stride]
    # Last legal BWF sample of the 48k day, represented without floating point.
    render('day-end','pcm24',151,17,GAINS,zero=86400*SR-168)
    hot=copy.deepcopy(GAINS)
    hot[0][2][2]=hot[1][2][2]=16
    render('float-headroom','float32',0,END,hot)
    assert result['float-headroom']['peaks'][2][2]>1
    q=copy.deepcopy(args);q['routes']=[route(t,g) for t,g in zip(trids,hot)];reject(q,'PCM24 overload')
    q=copy.deepcopy(args);q['routes'][0]['surround71'].pop('BL');reject(q,'')
    q=copy.deepcopy(args);q['routes'][0]['surround51']['BL']=q['routes'][0]['surround51'].pop('SL');reject(q,'')
    q=copy.deepcopy(args);q['routes'][0]['stereo']['FL']=16.01;reject(q,'')
    reject(args|dict(routes=args['routes']*2),'duplicate bed track')
    reject(args|dict(record_zero_bwf_time_reference=str(SR*86400-1)),'record day')
    reject(args|dict(record_zero_bwf_time_reference='1.0'),'')
    reject(args|dict(record_start_sample='-12'),'')
    reject(args|dict(encoding='atmos'),'')
    for opts,phrase in [(dict(solo=True),'solo'),(dict(muted=True),'unmuted')]:
        c('set_track',track_id=trids[0],**opts);reject(args,phrase);c('undo')
    first=manifest['takes'][0]['channels'][0];cid=first['edits'][0]['clip_id']
    c('set_audio',clip_id=cid,volume=.5);reject(args,'unity mono');c('undo')
    c('set_native_pcm_clock',clip_id=cid,enabled=False);reject(args,'set_native_pcm_clock');c('undo')
    c('trim_clip',clip_id=cid,in_point=5/96000);reject(args,'leading FIR handles');c('undo')
    src=turn/first['wav'];original=src.read_bytes();stat=src.stat();altered=bytearray(original);altered[-8]^=32
    src.write_bytes(altered);os.utime(src,ns=(stat.st_atime_ns,stat.st_mtime_ns))
    try:reject(args,'content identity mismatch')
    finally:src.write_bytes(original);os.utime(src,ns=(stat.st_atime_ns,stat.st_mtime_ns))
    other=src.with_suffix('.real');src.rename(other)
    try:
        try:src.symlink_to(other)
        except (OSError,NotImplementedError):pass
        else:reject(args,'bounded regular WAVE');src.unlink()
    finally:other.rename(src)
    dest=d/'pcm-full';state={p.name:sha(p.read_bytes()) for p in dest.iterdir()}
    refused(lambda:c(CMD,dest_dir=str(dest),**args),'already exists');refusals+=1
    assert state=={p.name:sha(p.read_bytes()) for p in dest.iterdir()} and c('get_project')==baseline
    summary=dict(native_edits=10,original_rates=[48000,96000],layouts=['stereo','5.1(side)','7.1'],full_record_samples=END,
                 output_files=3*len(result),independent_and_ffmpeg_verified_data_bytes=verified,refusals=refusals,
                 exact_crop=True,float_headroom_peak=result['float-headroom']['peaks'][2][2],prints=result)
    print(json.dumps(summary));return summary

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-native-bed-') as tmp,Kimo(str(exe),timeout=180) as k:proof(k,Path(tmp))

"""Actual explicitly authored mono native envelope handoffs, independent PCM
word, same-phase FIR, signed key clock and named speaker output oracle.
Nonmusical original technical fixtures only."""
import copy, json, math, os, struct, tempfile, wave
from pathlib import Path
from native_sound_bed_stdio import (
    inputs,build_guide,binding,BEFORE,AFTER,EDITS,END,TAKES,SR,ZERO,GAINS,
    LAYOUTS,CMD,route,independent,expected_bytes,inspect_file,sha,Kimo,refused,ROOT)
from native_pcm_clock_stdio import kernel

MODE='native_sample_v1'

def print_bed(c,d,name,tids,lanes,gains,count,start=0,encoding='pcm24',mode=MODE):
    dest=d/name
    args=dict(dest_dir=str(dest),record_start_sample=start,sample_frames=count,
              record_zero_bwf_time_reference=str(ZERO),encoding=encoding,
              routes=[route(t,g) for t,g in zip(tids,gains)])
    if mode is not None:args['clip_envelopes']=mode
    old=c('get_project');r=c(CMD,**args);assert c('get_project')==old and r['source_reverified'] and not r['project_changed']
    raw=(dest/'manifest.json').read_bytes();m=json.loads(raw)
    assert sha(raw)==r['manifest_sha256']
    assert m['schema']==('kimo.native-production-bed.2' if mode==MODE else 'kimo.native-production-bed.1')
    if mode==MODE:assert m['clip_envelopes']==MODE and all('clip_envelope' in e for row in m['tracks'] for e in row['edits'])
    assert m['outputs']==r['outputs']
    output=[]
    for i,row in enumerate(m['outputs']):
        exp=expected_bytes(lanes,gains,i,encoding,start,count)
        output.append(inspect_file(dest/row['file'],row,i,encoding,start,count,exp,ZERO+start))
    return output,m,sum(map(len,output))

def shape(n,d,kind):
    if n>=d or not d:return 1.
    if n<=0:return 0.
    t=n/d
    if kind=='linear':return t
    if kind=='equal_power':return math.sin(t*(math.pi/2))
    if kind=='smooth':return t*t*(3-2*t)
    raise AssertionError(kind)

def key_gain(t,keys,base):
    if not keys:return base
    if t<=keys[0][0]:return keys[0][1]
    for (a,g,e),(b,h,_) in zip(keys,keys[1:]):
        if t==b:return h
        if t<b:return g if e=='hold' else g+(h-g)*((t-a)/(b-a))
    return keys[-1][1]

def author(c,cid,count,base,fade1,fade2,curve,keys):
    c('set_audio',clip_id=cid,volume=base,fade_in=fade1/SR,fade_out=fade2/SR,fade_curve=curve)
    for t,g,e in keys:c('set_audio_volume_key',clip_id=cid,time=t/SR,value=g,ease=e)
    return [key_gain(t,keys,base)*shape(t,fade1,curve)*shape(count-t,fade2,curve) for t in range(count)]

def mono(path,v,rate):
    with wave.open(str(path),'wb') as f:
        f.setnchannels(1);f.setsampwidth(3);f.setframerate(rate)
        f.writeframes(b''.join(v.to_bytes(3,'little',signed=True) for v in v))

def clip(c,asset,start,count,native,rate,tid=None):
    q=c('add_audio_clip',asset_id=asset,start=start/SR,duration=count/SR,in_point=native/rate,
        **({'track_id':tid} if tid is not None else {}))
    c('set_native_pcm_clock',clip_id=q['clip_id']);return q

def render_count(c,d,tids,lanes,gains,n,label):
    a,m,nb=print_bed(c,d,label+'-pcm24',tids,lanes,gains,n)
    b,_,nbf=print_bed(c,d,label+'-float32',tids,lanes,gains,n,encoding='float32')
    return a,b,m,nb+nbf

def proof(k,d):
    c=k.call;verified=0;negatives=0
    data=inputs(d);aids,guide,_=build_guide(c,data);turn=d/'matchback'
    c('conform_production_sound_guide',guide_track_id=guide,takes=[binding(v,a) for v,a in zip(data,aids)],handle_before=BEFORE,handle_after=AFTER,dest_dir=str(turn))
    meta=json.loads((turn/'matchback-map.json').read_bytes());tids=[v['track_id'] for v in meta['takes'][0]['channels']]
    c('load_project',path=str(turn/'sound.kimo'))
    for t in tids:c('set_track',track_id=t,muted=False)
    lanes=independent(data);original=[x.copy() for x in lanes]
    # A completely neutral opt-in must be exactly the old unmarked/native
    # unity route; compare actual codec bytes and header SHA at equal clock.
    prior,mp,np=print_bed(c,d,'unity-default',tids,lanes,GAINS,1291,start=73,encoding='float32',mode=None)
    marked,mm,nm=print_bed(c,d,'unity-opt-in',tids,lanes,GAINS,1291,start=73,encoding='float32')
    assert prior==marked and [x['file_sha256'] for x in mp['outputs']]==[x['file_sha256'] for x in mm['outputs']]
    assert all('clip_envelope' not in e for t in mp['tracks'] for e in t['edits'])
    verified+=np+nm
    original_edits={}
    for i in range(2):
        for take in meta['takes']:
            for e in take['channels'][i]['edits']:
                cid=e['clip_id'];start=e['record_start_sample'];n=e['record_out_exclusive_sample']-start
                # Distinct per-clip fader choices and fades, with all three
                # public shapes and matching gain-key Hold/Linear transitions.
                idx=next(j for j,(_,_,s,_) in enumerate(EDITS) if s==start)
                base=[.5,.75,1.25,.875,1.][idx]
                keys=[] if idx%2 else [(31,.25,'linear'),(n//2,.875,'hold'),(n-13,.5,'linear')]
                fade1=233+i*17;fade2=377+i*13;curve=['smooth','equal_power','linear'][idx%3]
                if idx==0:keys=[(15,.25,'linear'),(n//2,.875,'hold'),(n-13,.5,'linear')]
                g=author(c,cid,n,base,fade1,fade2,curve,keys)
                lanes[i][start:start+n]=[v*a for v,a in zip(original[i][start:start+n],g)]
                original_edits[cid]=(i,start,n,fade1,fade2)
    # Source parent packets are offline; exact retained native mono pinned ISO
    # media alone must reconstruct the printed dialogue. No proxy, no stereo decode.
    for v in data:
        for f in ['source','guide']:v[f].rename(v[f].with_suffix('.offline'))
    for t in meta['takes']:
        for f in ['source_wav','guide_wav','original_wav']:
            if f in t:
                p=turn/t[f]
                if p.exists():p.rename(p.with_suffix('.offline'))
    state=c('get_project');no=d/'never'
    base_args=dict(dest_dir=str(no),record_start_sample=0,sample_frames=END,record_zero_bwf_time_reference=str(ZERO),
                   encoding='pcm24',routes=[route(t,g) for t,g in zip(tids,GAINS)],clip_envelopes=MODE)
    def reject(args,phrase):
        nonlocal negatives
        before=c('get_project');refused(lambda:c(CMD,**args),phrase)
        assert not no.exists() and c('get_project')==before and not list(d.glob('.kimo-recorder-channels-*'));negatives+=1
    reject(base_args|dict(clip_envelopes='unity_only'),'unity mono')
    reject(base_args|dict(clip_envelopes='other'),'')
    for mutation,phrase in [
        (('set_audio',dict(fade_in=123.5/SR)),'exact signed'),
        (('set_audio',dict(fade_out=-10/SR)),'nonnegative fade'),
        (('set_audio',dict(volume=4.1)),'0..4 gain'),
        (('set_audio_volume_key',dict(time=37.5/SR,value=.4,ease='linear')),'exact signed'),
        (('set_audio_volume_key',dict(time=37/SR,value=.4,ease='in_out')),'linear/hold'),
        (('set_audio_pan_key',dict(time=50/SR,value=.2,ease='linear')),'unity mono'),
        (('set_audio',dict(compress=True)),'')]:
        # Some unsupported native settings can already be blocked by the
        # engine's ordinary command validator; either level must fail closed.
        tool,kwargs=mutation;cid=next(iter(original_edits))
        try:c(tool,clip_id=cid,**kwargs)
        except Exception as e:
            from mcp_client import KimoError
            assert isinstance(e,KimoError),e;assert c('get_project')==state;negatives+=1
        else:reject(base_args,phrase);c('undo');assert c('get_project')==state
    a,b,m,nb=render_count(c,d,tids,lanes,GAINS,END,'matched');verified+=nb
    # The complete native half-open waveform survives actual edits inside
    # both fade and key segments. Existing slice code retains negative keys
    # and offsets, not a rebaked envelope with new endpoints.
    cid=next(cid for cid,(i,s,n,_,_) in original_edits.items() if i==0 and s==EDITS[0][2])
    _,start,n,fade1,fade2=original_edits[cid]
    first=c('split_clip',clip_id=cid,at=(start+107)/SR)['right_clip_id']
    second=c('split_clip',clip_id=first,at=(start+n-151)/SR)['right_clip_id']
    split,mm,nb=print_bed(c,d,'matched-split',tids,lanes,GAINS,END,encoding='float32');verified+=nb
    assert split==b
    entries={e['clip_id']:e['clip_envelope'] for t in mm['tracks'] for e in t['edits']}
    assert entries[first]['fade_in']['offset_ticks']==107
    assert entries[first]['volume']['keys'][0]['tick']==15-107
    assert entries[first]['fade_out']['offset_ticks']==151
    assert entries[second]['fade_in']['offset_ticks']==n-151
    assert entries[cid]['fade_out']['offset_ticks']==n-107
    crop_start=85;crop_n=5091
    crop,_,nb=print_bed(c,d,'matched-split-crop',tids,lanes,GAINS,crop_n,start=crop_start);verified+=nb
    for row,whole,layout in zip(crop,a,LAYOUTS):
        stride=3*len(layout[2]);assert row==whole[crop_start*stride:(crop_start+crop_n)*stride]
    saved=turn/'saved-fades.kimo';c('save_project',path=str(saved));c('new_project');c('load_project',path=str(saved))
    replay,_,nb=print_bed(c,d,'matched-reopen',tids,lanes,GAINS,END,encoding='float32');verified+=nb
    assert replay==b
    # Same-stat source mutation must fail even after successful warm print.
    wav=turn/meta['takes'][0]['channels'][0]['wav'];raw=wav.read_bytes();st=wav.stat();altered=bytearray(raw);altered[-12]^=1
    wav.write_bytes(altered);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:reject(base_args,'content identity mismatch')
    finally:wav.write_bytes(raw);os.utime(wav,ns=(st.st_atime_ns,st.st_mtime_ns))
    # Coherent 96k odd-phase mic handoff. Both lanes reference the exact same
    # physical source addresses, so a linear overlap must not change the
    # original native scalar sample. Independent deterministic test data includes
    # distinct waveform content and non-zero left/right FIR handles.
    c('new_project',width=64,height=64,fps=25)
    N=4096;first_native=513;join_start=1419;join_end=3020
    vals=[((j*18371+177)%1440377-720188) for j in range(10002)]
    file=d/'coherent-96.wav';mono(file,vals,96000)
    asset=c('import_media',path=str(file))['asset_id'];c('pin_original_media',asset_ids=[asset])
    L=clip(c,asset,0,join_end,first_native,96000);R=clip(c,asset,join_start,N-join_start,first_native+join_start*2,96000)
    c('set_audio',clip_id=L['clip_id'],fade_out=(join_end-join_start)/SR,fade_curve='linear')
    c('set_audio',clip_id=R['clip_id'],fade_in=(join_end-join_start)/SR,fade_curve='linear')
    h=kernel()
    def fir(center):
        words=vals[center-128:center+129]
        if all(a+b==2*vals[center] for a,b in zip(words[:128],reversed(words[129:]))):return vals[center]/8388608
        return math.fsum(a*b/8388608 for a,b in zip(words,h))
    source=[fir(i) for i in range(first_native,first_native+2*N,2)]
    coherent=[source,[0.]*N]
    same_gains=[[[1,1],[0,0,1,0,0,0],[0,0,1,0,0,0,0,0]]]*2
    lr=[L['track_id'],R['track_id']]
    ac,bc,_,nb=render_count(c,d,lr,coherent,same_gains,N,'coherent');verified+=nb
    # Real waveform with a coherent phase: output is the single source, not
    # a -3 dB downmix or equal-power gain bump at the transition.
    assert ac[0]==b''.join(ac[0][i:i+3]*2 for i in range(0,len(ac[0]),6))
    cut,_,nb=print_bed(c,d,'coherent-crop',lr,coherent,same_gains,1051,start=2013,encoding='float32');verified+=nb
    assert all(x==y[2013*4*len(layout[2]):3064*4*len(layout[2])] for x,y,layout in zip(cut,bc,LAYOUTS))
    # Orthogonal equal-absolute-value 48k signals (not music): pointwise
    # power on separately routed mic channels is invariant; FC is the actual
    # sum and BR is the difference, so a signed route is also independently tested.
    c('new_project',width=64,height=64,fps=25);N=3072;A=2097152;begin=137
    p1=[A if i%2 else -A for i in range(N+512)]
    p2=[A if (i//2)%2 else -A for i in range(N+512)]
    ptrs=[d/'orthogonal-a.wav',d/'orthogonal-b.wav'];mono(ptrs[0],p1,SR);mono(ptrs[1],p2,SR)
    ai=[c('import_media',path=str(p))['asset_id'] for p in ptrs];c('pin_original_media',asset_ids=ai)
    left=clip(c,ai[0],0,N,begin,SR);right=clip(c,ai[1],0,N,begin,SR);pair=[left['track_id'],right['track_id']]
    c('set_audio',clip_id=left['clip_id'],fade_out=N/SR,fade_curve='equal_power')
    c('set_audio',clip_id=right['clip_id'],fade_in=N/SR,fade_curve='equal_power')
    sig1=p1[begin:begin+N];sig2=p2[begin:begin+N];assert sum(a*b for a,b in zip(sig1,sig2))==0
    lanes2=[[v/8388608*shape(N-i,N,'equal_power') for i,v in enumerate(sig1)],
            [v/8388608*shape(i,N,'equal_power') for i,v in enumerate(sig2)]]
    gains2=[[[1,0],[1,0,1,0,1,0],[1,0,1,0,1,1,0,1]],
            [[0,1],[0,1,1,0,0,1],[0,1,1,0,0,-1,1,0]]]
    ap,bp,_,nb=render_count(c,d,pair,lanes2,gains2,N,'equal-power');verified+=nb
    floats=list(struct.iter_unpack('<ff',bp[0]))
    powererr=max(abs((a*a+b*b)/(.25**2)-1) for a,b in floats)
    assert powererr<=2e-7,powererr
    # Overload occurs specifically because an authored envelope increases
    # the nominal source. Independent FLOAT32 proof preserves headroom;
    # PCM24 refuses before publishing all three destination files.
    c('set_audio',clip_id=left['clip_id'],volume=4.)
    hot=copy.deepcopy(gains2);hot[0][0][0]=2
    over=[ [v*4 for v in lanes2[0]],lanes2[1]]
    hot_f,hm,nb=print_bed(c,d,'envelope-hot',pair,over,hot,N,encoding='float32');verified+=nb
    assert hm['outputs'][0]['sample_absolute_peaks'][0]==2.
    reject(base_args|dict(sample_frames=N,routes=[route(t,g) for t,g in zip(pair,hot)]),'PCM24 overload')
    # Same ISO lane overlaps never pass merely because both have fades.
    clip(c,ai[1],1,10,begin,SR,tid=left['track_id'])
    reject(base_args|dict(sample_frames=N,routes=[route(t,g) for t,g in zip(pair,gains2)]),'overlapping edits')
    result=dict(independent_verified_payload_bytes=verified,refusals=negatives,matched_mixed_rate_edits=10,
                exact_split_crop_reopen=True,unity_opt_in_byte_exact=True,coherent_unattenuated_odd_phase_samples=4096,
                independent_equal_power_records=N,relative_measured_power_error=powererr,
                headroom_peak=hm['outputs'][0]['sample_absolute_peaks'][0],
                no_automatic_loudness_claim=True)
    print(json.dumps(result));return result

if __name__=='__main__':
    exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
    with tempfile.TemporaryDirectory(prefix='kimo-native-bed-envelope-') as t,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(t))

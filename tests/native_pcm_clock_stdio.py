"""Independent exact source-phase PCM, actual native MCP mix/preview/delivery.
Original deterministic nonmusical impulses and technical tones only.
The FIR oracle uses two-sided math.fsum rather than native pairwise sums.
"""
import base64,hashlib,json,math,os,struct,subprocess,tempfile,time,wave
from pathlib import Path
from surround_master_stdio import Kimo,refused,ROOT

SR=48000
N=19200
R=128
F32=lambda v:struct.unpack('<f',struct.pack('<f',v))[0]
SHA=lambda b:hashlib.sha256(b).hexdigest()

def i0(x):
 # Independent factorial-series evaluation, no production recurrence.
 return math.fsum((x*x/4)**k/math.factorial(k)**2 for k in range(45))

def kernel():
 fc=22500/96000;beta=10.5
 h=[(2*fc if i==0 else math.sin(2*math.pi*fc*i)/(math.pi*i))*i0(beta*math.sqrt(max(0,1-(i/R)**2)))/i0(beta) for i in range(-R,R+1)]
 dc=math.fsum(h);return [v/dc for v in h]

def frequency_response(h,f):
 return abs(math.fsum(x*math.cos(2*math.pi*f*(j-R)/96000) for j,x in enumerate(h)))

def source96(path):
 # Independent L passband / R ultrasonic stopband, plus isolated
 # asymmetric source-clock markers outside the measured tone interval.
 v=[]
 for i in range(32769):
  t=i/96000
  left=.11*math.cos(2*math.pi*1000*t)+.08*math.sin(2*math.pi*18000*t)+.065*math.cos(2*math.pi*21000*t)
  right=.12*math.sin(2*math.pi*26000*t)+.1*math.cos(2*math.pi*33000*t)+.07*math.sin(2*math.pi*41000*t)
  if i>=17000:left=right=0.
  if i in (0,20001,32768):left+=.39;right-=.29
  v.append((round(left*8388608),round(right*8388608)))
 raw=b''.join(x.to_bytes(3,'little',signed=True) for row in v for x in row)
 with wave.open(str(path),'wb') as w:
  w.setnchannels(2);w.setsampwidth(3);w.setframerate(96000);w.writeframes(raw)
 return [tuple(x/8388608 for x in row) for row in v]

def source48(path):
 v=[(((i*193+17)%16001-8000),((i*253+101)%12001-6000)) for i in range(10000)]
 with wave.open(str(path),'wb') as w:
  w.setnchannels(2);w.setsampwidth(2);w.setframerate(SR);w.writeframes(b''.join(struct.pack('<hh',*x) for x in v))
 return [tuple(x/32768 for x in row) for row in v]

def source_float(path):
 # Float32 headroom remains exact on source read. Program gain is separate.
 v=[(F32((i%17-8)/2.5),F32((i%13-6)/2.5)) for i in range(3000)]
 raw=b''.join(struct.pack('<ff',*x) for x in v)
 fmt=struct.pack('<HHIIHHH',3,2,SR,SR*8,8,32,0);fact=struct.pack('<I',len(v))
 chunk=lambda t,b:t+struct.pack('<I',len(b))+b+(b'\0' if len(b)%2 else b'')
 data=b'WAVE'+chunk(b'fmt ',fmt)+chunk(b'fact',fact)+chunk(b'data',raw)
 path.write_bytes(b'RIFF'+struct.pack('<I',len(data))+data)
 return v

def oracle(v,h,first,count,rate):
 if rate==SR:return [tuple(F32(a) for a in x) for x in v[first:first+count]]
 result=[]
 for i in range(count):
  center=first+2*i;lo=max(0,center-R);hi=min(len(v),center+R+1)
  result.append(tuple(F32(math.fsum(v[j][ch]*h[j-center+R] for j in range(lo,hi))) for ch in range(2)))
 return result

def planar(rows):
 return b''.join(struct.pack('<f',x[ch]) for ch in range(2) for x in rows)
def interleaved(rows):
 return b''.join(struct.pack('<ff',*x) for x in rows)
def unpack(b):
 n=len(b)//4;v=struct.unpack('<'+'f'*n,b);return list(zip(v[:n//2],v[n//2:]))
def maximum(a,b):
 assert len(a)==len(b),(len(a),len(b))
 return max((abs(x-y) for q,r in zip(a,b) for x,y in zip(q,r)),default=0.)
def samples(c,clip,count,stage='source',start=0):
 t='mix' if clip=='mix' else 'clip:'+clip
 result=c('read_samples',target=t,start=start/SR,end=(start+count)/SR,stage=stage if t!='mix' else 'post_mix',format='base64_f32le')
 b=base64.b64decode(result['data']);assert result['n_samples']==count and SHA(b)==result['hash']
 return unpack(b)
def raw24(path):
 return subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-c:a','pcm_s24le','-f','s24le','-'])
def amplitude(v,ch,f,first):
 n=len(v)
 re=math.fsum(x[ch]*math.cos(2*math.pi*f*(first+2*i)/96000) for i,x in enumerate(v))
 im=math.fsum(x[ch]*math.sin(2*math.pi*f*(first+2*i)/96000) for i,x in enumerate(v))
 return 2*math.hypot(re,im)/n

def proof(k,d):
 c=k.call
 c('new_project',width=64,height=64,fps=25)
 a=d/'native-96.wav';b=d/'native-48.wav';f=d/'headroom-48.wav'
 originals=[a,b,f];v=[source96(a),source48(b),source_float(f)];h=kernel()
 hashes={x:SHA(x.read_bytes()) for x in originals}
 ids=[c('import_media',path=str(x))['asset_id'] for x in originals]
 # (source, native rate, exact native in, record first/count, gain)
 specs=[(0,96000,301,0,8000,.4),(0,96000,302,8000,5000,.5),
        (0,96000,15001,14400,4800,.6),(1,48000,203,3000,6000,.2),
        (2,48000,11,2000,1000,.025)]
 clips=[]
 for src,rate,first,record,count,g in specs:
  clips.append(c('add_audio_clip',asset_id=ids[src],start=record/SR,duration=count/SR,in_point=first/rate,volume=g)['clip_id'])
 before=c('get_project');refused(lambda:c('set_native_pcm_clock',clip_id=clips[0]),'pin_original_media');assert c('get_project')==before
 c('pin_original_media',asset_ids=ids)
 want=[];actual=[];source_error=0.
 for cid,(src,rate,first,record,count,g) in zip(clips,specs):
  r=c('set_native_pcm_clock',clip_id=cid);clock=r['clock']
  assert clock['rate']==rate and clock['sha256']==hashes[originals[src]] and clock['frames']==len(v[src])
  assert (r['native_source_in_sample'],r['native_source_out_exclusive_sample'],r['record_samples'])==(first,first+count*(rate//SR),count)
  expected=oracle(v[src],h,first,count,rate);got=samples(c,cid,count)
  source_error=max(source_error,maximum(got,expected));want.append(expected);actual.append(got)
  if rate==SR:assert planar(got)==planar(expected)
  assert samples(c,cid,count,'post_filter')==got
 assert source_error<6e-8,source_error
 assert max(abs(y) for row in actual[-1] for y in row)>3.,'source F32 headroom silently clipped'
 # Independent frequency oracle applies the actual source coordinate phase
 # to 0.1s complete periods, strictly away from source edges and markers.
 measured=actual[0][:4800];passband={freq:20*math.log10(amplitude(measured,0,freq,301)/amp) for freq,amp in [(1000,.11),(18000,.08),(21000,.065)]}
 stopband={freq:20*math.log10(max(1e-30,amplitude(measured,1,freq,301))/amp) for freq,amp in [(26000,.12),(33000,.1),(41000,.07)]}
 assert max(abs(q) for q in passband.values())<.0002,passband
 assert max(stopband.values())<-100,stopband
 theoretical_pass=max(abs(20*math.log10(frequency_response(h,freq))) for freq in range(0,21001,50))
 theoretical_stop=max(20*math.log10(max(1e-30,frequency_response(h,freq))) for freq in range(24000,48001,50))
 assert theoretical_pass<.0001 and theoretical_stop<-105
 # Distinct odd/even phases, not equal result after rounding to 48k.
 phase_delta=maximum(actual[0][:5000],actual[1]);assert phase_delta>.05,phase_delta
 # Isolated impulse at source 20,001 exactly hits output index 2500,
 # without filter delay or channel offset.
 pulse_i=(20001-15001)//2
 for ch in range(2):
  peak=max(range(pulse_i-140,pulse_i+141),key=lambda i:abs(actual[2][i][ch]));assert peak==pulse_i,(ch,peak)
 # Independent float32 accumulation; no limiter activity in this mix.
 w=[[0.,0.] for _ in range(N)]
 for arr,(_,_,_,record,count,g) in zip(want,specs):
  for i,row in enumerate(arr):
   for ch in range(2):w[record+i][ch]=F32(w[record+i][ch]+F32(row[ch]*F32(g)))
 mix=samples(c,'mix',N);mix_error=maximum(mix,w);assert mix_error<1e-7,mix_error
 # Actual whole/split/crop identity, phase unchanged on the right half.
 split=3457;right=c('split_clip',clip_id=clips[0],at=split/SR)['right_clip_id']
 assert planar(samples(c,clips[0],split)+samples(c,right,8000-split))==planar(actual[0])
 assert planar(samples(c,'mix',N))==planar(mix)
 c('undo');assert planar(samples(c,'mix',N))==planar(mix)
 c('trim_clip',clip_id=clips[0],in_point=(301+2*937)/96000,duration=2931/SR)
 assert planar(samples(c,clips[0],2931))==planar(actual[0][937:3868])
 c('undo');assert planar(samples(c,'mix',N))==planar(mix)
 # Save/reopen with reader gate and preserve actual source-bound profile.
 proj=d/'native-phase.kimo';c('save_project',path=str(proj));saved=json.loads(proj.read_text());assert saved['kimo']['schema_version']>=24
 c('new_project',width=64,height=64,fps=25);c('load_project',path=str(proj));assert planar(samples(c,'mix',N))==planar(mix)
 # Actual PCM delivery, actual fractionally-cropped alpha movie audio,
 # actual preview_range internal PCM hash and native preview_stream chunk.
 full=d/'mix24.wav';c('export_audio_as',path=str(full));full_pcm=raw24(full);assert len(full_pcm)==N*6
 a24=[int.from_bytes(full_pcm[i:i+3],'little',signed=True)/8388608 for i in range(0,len(full_pcm),3)]
 err24=max(abs(x-y) for x,y in zip(a24,[y for row in w for y in row]));assert err24<2.5/8388608,err24
 movie=d/'crop.mov';lo,hi=1920,11520
 c('export_alpha',format='prores4444',path=str(movie),start=lo/SR,end=hi/SR,audio=True)
 assert raw24(movie)==full_pcm[lo*6:hi*6], 'range audio differs from whole native mix'
 pr=c('preview_range',path=str(d/'preview.mp4'),start=lo/SR,end=hi/SR,scale=.5,audio=True,use_proxies=False)
 assert pr['audio']['samples']==hi-lo and pr['audio']['pcm_sha256']==SHA(interleaved(mix[lo:hi]))
 legacy=d/'mix16.wav';c('export_audio',path=str(legacy))
 with wave.open(str(legacy),'rb') as reader:pcm16=reader.readframes(reader.getnframes());assert reader.getnframes()==N
 pdir=d/'viewer';c('preview_stream',op='start',dir=str(pdir),media_mode='originals',scale=.5,time=0,playing=False)
 try:
  for _ in range(300):
   p=c('preview_stream',op='status')
   assert not p.get('audio_error'),p
   if p['audio']:break
   time.sleep(.05)
  else:raise AssertionError('native preview audio never ready')
  chunk=p['audio'][0];assert chunk['start']==0 and abs(chunk['end']-N/SR)<1e-10
  with wave.open(str(pdir/chunk['name']),'rb') as r:assert r.getnframes()==N and r.readframes(N)==pcm16
 finally:c('preview_stream',op='stop')
 # Unsafe edits, unsupported consumer, stale exact pin and lower reader
 # declaration must leave the actual project/output unchanged.
 before=c('get_project');negatives=0
 def reject(fn,phrase):
  nonlocal negatives
  refused(fn,phrase);assert c('get_project')==before;negatives+=1
 reject(lambda:c('trim_clip',clip_id=clips[0],in_point=301.5/96000),'exact 96000 Hz sample lattice')
 reject(lambda:c('move_clip',clip_id=clips[0],start=.5/SR),'exact 48000 Hz sample lattice')
 reject(lambda:c('trim_clip',clip_id=clips[0],duration=10),'exceeds exact native sample extent')
 reject(lambda:c('set_speed',clip_id=clips[0],speed=2),'straight audio-only edit')
 reject(lambda:c('set_audio',clip_id=clips[0],pitch=1),'straight audio-only edit')
 reject(lambda:c('group_clips',clip_ids=clips[:2]),'cannot be nested')
 reject(lambda:c('unpin_original_media',asset_ids=[ids[0]]),'requires original full media pin')
 reject(lambda:c('export_audio_as',path=str(d/'unsupported-6.wav'),channels=6),'stereo delivery')
 reject(lambda:c('export_aaf',path=str(d/'unsupported.aaf')),'legacy interchange cannot preserve')
 assert not (d/'unsupported-6.wav').exists() and not (d/'unsupported.aaf').exists()
 invalid=d/'old-reader.kimo';saved['kimo']['schema_version']=23;invalid.write_text(json.dumps(saved))
 reject(lambda:c('load_project',path=str(invalid)),'schema_version')
 original=a.read_bytes();st=a.stat();bad=bytearray(original);bad[44]^=1;a.write_bytes(bad);os.utime(a,ns=(st.st_atime_ns,st.st_mtime_ns));prior=full.read_bytes()
 try:
  reject(lambda:samples(c,'mix',N),'content identity mismatch')
  reject(lambda:c('export_audio_as',path=str(full),overwrite=True),'content identity mismatch');assert full.read_bytes()==prior
 finally:a.write_bytes(original);os.utime(a,ns=(st.st_atime_ns,st.st_mtime_ns))
 for p in originals:assert SHA(p.read_bytes())==hashes[p]
 assert planar(samples(c,'mix',N))==planar(mix)
 # Histories containing a clock retain the reader gate even after current
 # certificate removal. A template with an explicit native-clock op must also
 # carry that reader gate; legacy media-free template export is refused.
 for cid in clips:c('set_native_pcm_clock',clip_id=cid,enabled=False)
 history=d/'history-only-clock.kimo';c('save_project',path=str(history),with_history=True,history_steps=8)
 assert json.loads(history.read_text())['kimo']['schema_version']>=24
 assert 'native_pcm_clock' in Path(str(history)+'.history').read_text()
 bare=d/'ordinary-without-history.kimo';c('save_project',path=str(bare))
 assert json.loads(bare.read_text())['kimo']['schema_version']<24
 c('new_project',width=64,height=64,fps=25)
 c('template_define',name='clock_recipe',params=[{'name':'clip','type':'id'}],ops=[{'tool':'set_native_pcm_clock','args':{'clip_id':'{{clip}}'}}])
 t=d/'template-clock.kimo';c('save_project',path=str(t));assert json.loads(t.read_text())['kimo']['schema_version']>=24
 before=c('get_project');reject(lambda:c('export_template_package',name='clock_recipe',path=str(d/'legacy-template.json')),'native PCM clock templates require');assert not (d/'legacy-template.json').exists()
 # Valid RIFF cue + playlist: a consumer could repeat/skip native samples.
 # The certified raw linear clock must not ignore this alternate timeline.
 # Unknown structural chunks are similarly refused, not assumed metadata.
 c('new_project',width=64,height=64,fps=25)
 chunk=lambda t,x:t+struct.pack('<I',len(x))+x+(b'\0' if len(x)%2 else b'')
 cue=struct.pack('<III4sIII',1,1,500,b'data',0,0,500)
 playlist=struct.pack('<IIII',1,1,100,2)
 for name,extra in [('playlist',chunk(b'cue ',cue)+chunk(b'plst',playlist)),('unknown',chunk(b'XTRA',b'possible sample-order data'))]:
  altered=d/(name+'.wav');payload=b.read_bytes()[8:]+extra
  altered.write_bytes(b'RIFF'+struct.pack('<I',len(payload))+payload)
  aid=c('import_media',path=str(altered))['asset_id'];c('pin_original_media',asset_ids=[aid]);cid=c('add_audio_clip',asset_id=aid,start=0,duration=100/SR)['clip_id']
  before=c('get_project');reject(lambda:c('set_native_pcm_clock',clip_id=cid),'unsupported structural WAVE chunk')
 summary=dict(native_source_rates=[48000,96000],exact_source_words=sum(len(x)*2 for x in actual),source_oracle_max_error=source_error,mix_frames=N,mix_oracle_max_error=mix_error,actual_passband_db=passband,actual_stopband_db=stopband,fir_grid_passband_max_db=theoretical_pass,fir_grid_stopband_peak_db=theoretical_stop,odd_even_max_difference=phase_delta,impulse_center_sample=pulse_i,float32_headroom=max(abs(y) for row in actual[-1] for y in row),crop_split_reload_bit_exact=True,pcm24_range_equal=True,preview_stream_pcm16_equal=True,preview_range_pcm_hash_equal=True,pcm24_oracle_max_error=err24,source_bytes_unchanged=True,history_template_reader_gate=True,alternate_wave_timeline_refused=True,refusals=negatives)
 print(json.dumps(summary))
 return summary,mix,actual

if __name__=='__main__':
 exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
 with tempfile.TemporaryDirectory(prefix='kimo-native-pcm-clock-') as td,Kimo(str(exe),timeout=120) as k:proof(k,Path(td))

"""Independent native field recorder guide-to-alternate matchback; mixed native
48/96 PCM24, original nonmusical technical signals, actual edited guide cuts,
portable offline reconstruction and native embedded AAF return.
"""
import copy,json,os,struct,tempfile,math
from pathlib import Path
import xml.etree.ElementTree as ET
from production_bwf_stdio import wave,bext,track_xml,decode,ff,sha
from production_channel_expansion_stdio import physical_words,source_oracle
from native_pcm_clock_stdio import kernel,planar,samples,maximum,F32
from surround_master_stdio import Kimo,refused,ROOT
from embedded_audio_aaf_stdio import inspect,verify_pyaaf2

SR=48000;END=11520;BEFORE=129;AFTER=130
# Deliberately different physical and recorder IDs in each take. Lane identity
# is an explicit operator assignment, not guessed from physical indices.
TAKES=[dict(rate=96000,reference=(1<<32)-6,frames=49649,offset=502,guide_frames=30001,guide=1,
            uid='RECORD-96-A',tracks={1:(2,'Mix L','L-MIX'),2:(4,'Mix R','R-MIX'),3:(9,'Boom α','ISO'),4:(6,'Lav R','ISO')},
            lanes=[3,4]),
       dict(rate=48000,reference=123456,frames=24001,offset=347,guide_frames=16001,guide=2,
            uid='RECORD-48-B',tracks={1:(3,'Mix L','L-MIX'),2:(7,'Mix R','R-MIX'),3:(11,'Radio B','ISO'),4:(13,'Boom β','ISO')},
            lanes=[4,3])]
# take, guide-native source in, exact record sample, record length.
# Original sequence is reordered relative to source, with a repeated source
# address, non-frame-aligned starts, internal gaps and native96 odd phase.
EDITS=[(0,777,41,1919),(1,9135,2101,2333),(0,367,5000,1701),(1,1800,6900,2300),(0,777,9550,1970)]
LANES=['Boom','Radio']

def technical_pcm(frames,take):
 vals=[]
 for i in range(frames):
  for c in range(4):
   x=((i*(11307+c*527+take*389)+c*39971+take*99541)%(1<<20))-(1<<19)
   if i==(1279+137*c+take*301):x=(c+1)*171373
   vals.append(x.to_bytes(3,'little',signed=True))
 return b''.join(vals)

def xml_for(t,mono=False,parent=None,name=None):
 ref=t['reference']+(t['offset'] if mono else 0)
 x=ET.fromstring(track_xml(ref,rate=t['rate']).rstrip(b'\0'))
 x.find('FILE_UID').text=t['uid']+('-GUIDE' if mono else '')
 tr=x.find('TRACK_LIST');tr.clear()
 cols=[t['guide']] if mono else list(reversed(t['tracks']))
 ET.SubElement(tr,'TRACK_COUNT').text=str(len(cols))
 for p in cols:
  rec,n,fn=t['tracks'][p];q=ET.SubElement(tr,'TRACK')
  for tag,value in [('CHANNEL_INDEX',rec),('INTERLEAVE_INDEX',1 if mono else p),('NAME',name or n),('FUNCTION',fn)]:ET.SubElement(q,tag).text=str(value)
 hist=x.find('HISTORY');hist.clear()
 ET.SubElement(hist,'ORIGINAL_FILENAME').text='independent-guide.wav' if mono else 'original-recorder.wav'
 if mono:ET.SubElement(hist,'PARENT_UID').text=t['uid'] if parent is None else parent
 return ET.tostring(x,encoding='utf-8',xml_declaration=True)+b'\0'

def inputs(d):
 data=[]
 for i,t in enumerate(TAKES):
  raw=technical_pcm(t['frames'],i);source=d/f'original-{i}.wav';guide=d/f'editorial-guide-{i}.wav'
  full=wave(raw,reference=t['reference'],ixml=xml_for(t),rate=t['rate'],rf64=i==0);source.write_bytes(full)
  guide_pcm=physical_words(raw,t['guide'])[t['offset']*3:(t['offset']+t['guide_frames'])*3]
  gf=wave(guide_pcm,reference=t['reference']+t['offset'],ixml=xml_for(t,True),rate=t['rate'],channels=1,rf64=False);guide.write_bytes(gf)
  assert ff(guide)==guide_pcm
  data.append(dict(t=t,raw=raw,source=source,source_bytes=full,guide=guide,guide_bytes=gf,guide_pcm=guide_pcm))
 return data

def binding(data,aid):
 t=data['t'];return dict(guide_asset_id=aid,expected_guide_sha256=sha(data['guide_bytes']),source_path=str(data['source']),expected_source_sha256=sha(data['source_bytes']),
     guide_source_start_native_sample=t['offset'],guide_interleave_index=t['guide'],guide_recorder_channel_index=t['tracks'][t['guide']][0],
     channels=[dict(lane=label,interleave_index=p,recorder_channel_index=t['tracks'][p][0]) for label,p in zip(LANES,t['lanes'])])

def build_guide(c,data):
 c('new_project',width=64,height=64,fps=25)
 aids=[c('import_media',path=str(v['guide']))['asset_id'] for v in data];c('pin_original_media',asset_ids=aids)
 ids={};track=None
 for i in [2,0,4,1,3]:
  take,first,record,n=EDITS[i];rate=TAKES[take]['rate']
  kw={} if track is None else dict(track_id=track)
  r=c('add_audio_clip',asset_id=aids[take],start=record/SR,duration=n/SR,in_point=first/rate,**kw);track=r['track_id'];ids[i]=r['clip_id']
  if rate==96000:c('set_native_pcm_clock',clip_id=r['clip_id'])
 # Actual unrelated picture extends beyond the guide; the separate sound
 # package preserves the guide cut extent, not inferred picture padding.
 pic=c('add_track')['track_id'];c('add_clip',track_id=pic,source_type='solid',start=0,duration=.4,color=[.2,.4,.6,1])
 return aids,track,ids

def verify_package(d,dest,data,ids,r):
 m=json.loads((dest/'matchback-map.json').read_text());proj=json.loads((dest/'sound.kimo').read_text())
 assert m['schema']=='kimo.verified-production-guide-matchback.1' and m['guide_cut_count']==5 and r['alternate_edit_count']==10
 assert r['record_out_exclusive_sample']==END==m['guide_record_out_exclusive_sample'] and r['all_tracks_initially_muted'] and not r['project_changed'] and not r['source_pcm_transcoded'] and not r['guide_sync_inferred']
 assert m['project_schema_version']>=24 and proj['kimo']['schema_version']>=24
 assert r['project_sha256']==sha((dest/'sound.kimo').read_bytes()) and r['manifest_sha256']==sha((dest/'matchback-map.json').read_bytes())
 assert [q['name'] for q in proj['tracks']]==LANES and all(q['muted'] and not q['solo'] and not q['locked'] and len(q['clips'])==5 for q in proj['tracks'])
 assert [q['id'] for q in proj['tracks']]==[m['takes'][0]['channels'][i]['track_id'] for i in range(2)]
 file_words=0;all_edits={};raw_by_asset={};source_frames={}
 for idx,(v,take) in enumerate(zip(data,m['takes'])):
  t=v['t'];rate=t['rate'];ratio=rate//SR;expected_edits={ids[i]:e for i,e in enumerate(EDITS) if e[0]==idx}
  lo=min(t['offset']+e[1] for e in expected_edits.values())-BEFORE
  hi=max(t['offset']+e[1]+e[3]*ratio for e in expected_edits.values())+AFTER
  ref=t['reference']+lo
  assert take['guide_source_start_native_sample']==t['offset'] and take['whole_guide_words_exact']==t['guide_frames'] and take['source_native_rate']==rate
  assert take['guide_file_sha256']==sha(v['guide_bytes']) and take['original_file_sha256']==sha(v['source_bytes'])
  assert (dest/take['guide_wav']).read_bytes()==v['guide_bytes'] and (dest/take['original_wav']).read_bytes()==v['source_bytes']
  assert (take['extracted_source_in_native_sample'],take['extracted_source_out_exclusive_native_sample'])==(lo,hi)
  assert take['selected_interleaved_native_pcm_sha256']==sha(v['raw'][lo*12:hi*12])
  for i,row in enumerate(take['channels']):
   physical=t['lanes'][i];rec,name,fn=t['tracks'][physical]
   assert (row['lane'],row['source_interleave_index'],row['source_recorder_channel_index'])==(LANES[i],physical,rec)
   p=dest/row['wav'];actual=decode(p.read_bytes());expected=physical_words(v['raw'],physical)[lo*3:hi*3]
   assert actual[b'data']==expected==ff(p) and row['native_pcm_sha256']==sha(expected) and row['wav_sha256']==sha(p.read_bytes())
   assert row['sample_frames']==hi-lo and struct.unpack('<I',actual[b'fact'])[0]==hi-lo
   assert struct.unpack('<HHIIHH',actual[b'fmt '])==(1,1,rate,rate*3,3,24)
   assert struct.unpack_from('<QH',actual[b'bext'],338)==(ref,2) and actual[b'bext'][348:412]==bytes(64)
   x=ET.fromstring(actual[b'iXML']);assert x.findtext('HISTORY/PARENT_UID')==t['uid'] and x.findtext('HISTORY/PARENT_FILENAME')==v['source'].name and x.findtext('FILE_UID') is None
   tr,=x.findall('TRACK_LIST/TRACK');assert [tr.findtext(k) for k in ['CHANNEL_INDEX','INTERLEAVE_INDEX','NAME','FUNCTION']]==[str(rec),'1',name,fn]
   assert (int(x.findtext('SPEED/TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI'))<<32)|int(x.findtext('SPEED/TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO'))==ref
   file_words+=hi-lo;raw_by_asset[row['asset_id']]=expected;source_frames[row['asset_id']]=(rate,lo)
   assert proj['assets'][row['asset_id']]['path']==row['wav'] and proj['editorial']['pinned_media'][row['asset_id']]['sha256']==row['wav_sha256']
   assert len(row['edits'])==len(expected_edits)
   for e in row['edits']:
    _,first,record,n=expected_edits[e['guide_clip_id']];original=t['offset']+first
    assert (e['record_start_sample'],e['record_out_exclusive_sample'],e['guide_source_in_native_sample'],e['original_source_in_native_sample'],e['original_source_out_exclusive_native_sample'],e['derived_source_in_native_sample'])==(record,record+n,first,original,original+n*ratio,original-lo)
    c=next(q for q in proj['tracks'][i]['clips'] if q['id']==e['clip_id'])
    assert c['audio']['native_pcm_clock']['sha256']==row['wav_sha256'] and c['audio']['native_pcm_clock']['rate']==rate
    all_edits[e['clip_id']]=(i,idx,physical,original,record,n,e['derived_source_in_native_sample'],row['asset_id'])
 assert file_words==r['native_alternate_words_verified'] and sum(t['guide_frames'] for t in TAKES)==r['native_guide_words_matched']
 return m,proj,all_edits,raw_by_asset,source_frames,file_words

def proof(k,d):
 c=k.call;data=inputs(d);aids,track,ids=build_guide(c,data);before=c('get_project')
 req=dict(guide_track_id=track,takes=[binding(v,a) for v,a in zip(data,aids)],handle_before=BEFORE,handle_after=AFTER)
 dest=d/'turnover';r=c('conform_production_sound_guide',dest_dir=str(dest),**req);assert c('get_project')==before
 m,p,edits,raw_by_asset,source_frames,words=verify_package(d,dest,data,ids,r)
 # Negatives use the actual guide and no output or project mutation.
 bad=d/'never';refusals=0
 def deny(opts,phrase):
  nonlocal refusals
  state=c('get_project');refused(lambda:c('conform_production_sound_guide',dest_dir=str(bad),**opts),phrase)
  assert not bad.exists() and c('get_project')==state;refusals+=1
 def changed(i,**updates):
  q=copy.deepcopy(req);q['takes'][i].update(updates);return q
 occupied=d/'occupied';occupied.mkdir();(occupied/'keep').write_bytes(b'prior')
 refused(lambda:c('conform_production_sound_guide',dest_dir=str(occupied),**req),'already exists');assert list(occupied.iterdir())==[occupied/'keep'];refusals+=1
 deny(changed(0,expected_guide_sha256='0'*64),'guide WAV pin/asset')
 deny(changed(0,expected_source_sha256='0'*64),'reviewed production recording full SHA256')
 deny(changed(0,guide_source_start_native_sample=TAKES[0]['offset']+1),'BWF date and exact declared sample-reference offset')
 deny(changed(0,guide_recorder_channel_index=99),'guide recorder/physical identity')
 deny(changed(0,channels=list(reversed(req['takes'][0]['channels']))),'same ordered alternate lanes')
 x=copy.deepcopy(req['takes'][0]['channels']);x[0]['recorder_channel_index']=99;deny(changed(0,channels=x),'disagrees with actual physical iXML')
 x=copy.deepcopy(req['takes'][0]['channels']);x[0]['interleave_index']=TAKES[0]['guide'];deny(changed(0,channels=x),'not the guide channel')
 deny(req|{'handle_before':127},'at least 128 real native FIR handles')
 deny(req|{'handle_before':50000},'insufficient original native handle before')
 deny(req|{'takes':req['takes'][:1]},'guide edit has no explicit reviewed source binding')
 # One native guide word *outside all edited guide ranges* changed in a
 # freshly reviewed original. Whole-guide byte comparison must still refuse.
 v=data[0];t=v['t'];one=bytearray(v['source_bytes']);at=one.index(b'data')+8+(t['offset']+24000)*12+(t['guide']-1)*3;one[at]^=1
 mismatch=d/'fresh-reviewed-wrong-guide-word.wav';mismatch.write_bytes(one)
 deny(changed(0,source_path=str(mismatch),expected_source_sha256=sha(one)),'guide raw native PCM differs')
 stat=v['source'].stat();wrong=bytearray(v['source_bytes']);wrong[one.index(b'data')+8]^=1;v['source'].write_bytes(wrong);os.utime(v['source'],ns=(stat.st_atime_ns,stat.st_mtime_ns))
 try:deny(req,'reviewed production recording full SHA256')
 finally:v['source'].write_bytes(v['source_bytes']);os.utime(v['source'],ns=(stat.st_atime_ns,stat.st_mtime_ns))
 gst=v['guide'].stat();gwrong=bytearray(v['guide_bytes']);gwrong[gwrong.index(b'data')+8]^=1;v['guide'].write_bytes(gwrong);os.utime(v['guide'],ns=(gst.st_atime_ns,gst.st_mtime_ns))
 try:deny(req,'reviewed production recording full SHA256')
 finally:v['guide'].write_bytes(v['guide_bytes']);os.utime(v['guide'],ns=(gst.st_atime_ns,gst.st_mtime_ns))
 link=d/'alias-original.wav'
 try:link.symlink_to(v['source'])
 except (OSError,NotImplementedError):pass
 else:deny(changed(0,source_path=str(link)),'regular non-symlink')
 if hasattr(os,'mkfifo'):
  fifo=d/'special.wav';os.mkfifo(fifo);deny(changed(0,source_path=str(fifo)),'regular non-symlink')
 # Actual guide cut identity invalidated, then restore one undo step.
 c('set_native_pcm_clock',clip_id=ids[0],enabled=False);deny(req,'actual pinned native PCM phase certificate');c('undo')
 c('set_audio',clip_id=ids[1],volume=.5);deny(req,'straight enabled unity');c('undo')
 c('add_audio_clip',asset_id=aids[1],track_id=track,start=2123/SR,duration=7/SR,in_point=3/SR);deny(req,'overlapping guide record cuts');c('undo')
 c('add_audio_clip',asset_id=aids[1],track_id=track,start=(END+.5)/SR,duration=9/SR,in_point=3/SR);deny(req,'exact 48000 Hz sample lattice');c('undo')
 c('add_audio_clip',asset_id=aids[1],track_id=track,start=(END+1)/SR,duration=9/SR,in_point=3.5/SR);deny(req,'exact 48000 Hz sample lattice');c('undo')
 c('trim_clip',clip_id=ids[2],in_point=1/96000);deny(req,'actual guide cut lacks real source FIR radius');c('undo')
 assert c('get_project')==before
 # Fresh unrelated metadata contradictions on independent guide file, explicit
 # native96 source and phase certificate. No assumptions about filename.
 for kind,xml,phrase in [('wrong-parent',xml_for(t,True,parent='OTHER-RECORDER'),'file/parent UID contradicts'),('wrong-role',xml_for(t,True,name='Unrelated input'),'declared name or function differs'),('no-track-map',None,'requires actual complete iXML TRACK_LIST')]:
  c('new_project',width=64,height=64,fps=25);f=d/(kind+'.wav');payload=wave(v['guide_pcm'],reference=t['reference']+t['offset'],ixml=xml,rate=t['rate'],channels=1,rf64=False);f.write_bytes(payload)
  a=c('import_media',path=str(f))['asset_id'];c('pin_original_media',asset_ids=[a]);g=c('add_audio_clip',asset_id=a,start=0,duration=100/SR,in_point=367/96000);c('set_native_pcm_clock',clip_id=g['clip_id'])
  q=binding(v|{'guide_bytes':payload},a);deny(dict(guide_track_id=g['track_id'],takes=[q],handle_before=BEFORE,handle_after=AFTER),phrase)
 # Distinct fully reviewed original/guide bytes can still declare the same
 # actual file UID; without a legitimate distinct metadata identity refuse.
 b=data[1];t2=b['t']|{'uid':data[0]['t']['uid']};src2=d/'duplicate-uid-original.wav';g2=d/'duplicate-uid-guide.wav'
 srcbytes=wave(b['raw'],reference=t2['reference'],ixml=xml_for(t2),rate=t2['rate'],rf64=False);src2.write_bytes(srcbytes)
 gbytes=wave(b['guide_pcm'],reference=t2['reference']+t2['offset'],ixml=xml_for(t2,True),rate=t2['rate'],channels=1,rf64=False);g2.write_bytes(gbytes)
 dupdata=[data[0],b|dict(t=t2,source=src2,source_bytes=srcbytes,guide=g2,guide_bytes=gbytes)]
 aa,tt,_=build_guide(c,dupdata);deny(dict(guide_track_id=tt,takes=[binding(v,a) for v,a in zip(dupdata,aa)],handle_before=BEFORE,handle_after=AFTER),'duplicate declared guide/original iXML file UID')
 # All external source paths and package originals offline; the editable
 # alternate PCM sources remain independently pinned and fully portable.
 for v in data:
  v['source'].rename(v['source'].with_suffix('.offline.wav'));v['guide'].rename(v['guide'].with_suffix('.offline.wav'))
 moved=d/'new-workstation';dest.rename(moved)
 for take in m['takes']:
  for field in ['guide_wav','original_wav']:
   p=moved/take[field];p.rename(p.with_suffix('.offline.wav'))
 c('load_project',path=str(moved/'sound.kimo'));assert all(a==0 for q in samples(c,'mix',END) for a in q)
 h=kernel();worst=0.;lane_signals=[];source_signals={}
 for lane in range(2):
  want=[(0.,0.)]*END
  for cid,(ln,idx,physical,original,record,n,derived,aid) in edits.items():
   if ln!=lane:continue
   rate=TAKES[idx]['rate'];expected=source_oracle(physical_words(data[idx]['raw'],physical),physical,original,n,rate,h)
   got=samples(c,cid,n);worst=max(worst,maximum(got,expected));want[record:record+n]=got;source_signals[cid]=got
  c('set_track',track_id=m['takes'][0]['channels'][lane]['track_id'],solo=True);actual=samples(c,'mix',END);assert planar(actual)==planar(want)
  lane_signals.append(actual);c('set_track',track_id=m['takes'][0]['channels'][lane]['track_id'],solo=False)
 assert worst<6e-8,worst
 # Keep actual edit intervals and source clock through exact centered crops.
 cid=next(cid for cid,e in edits.items() if e[:2]==(0,0));ln,idx,ph,orig,record,n,derived,aid=edits[cid]
 c('trim_clip',clip_id=cid,in_point=(derived+2*13)/96000,duration=(n-13)/SR);assert planar(samples(c,cid,n-13))==planar(source_signals[cid][13:]);c('undo')
 for lane in range(2):c('set_track',track_id=m['takes'][0]['channels'][lane]['track_id'],muted=False)
 mix=samples(c,'mix',END);expected=[tuple(F32(a+b) for a,b in zip(x,y)) for x,y in zip(*lane_signals)];assert planar(mix)==planar(expected)
 # Genuine editable native mixed-rate AAF handoff, independently inspect
 # actual essence words and each record/source reference while prior WAVs
 # are offline. Then reopen the self-contained AAF sound package and mix.
 out=d/'matchback-turnover.aaf';rr=c('export_aaf',path=str(out),audio_post=True,embedded_handles=BEFORE)
 assert rr['clips']==10 and rr['verified_embedded_essence'];moved.rename(d/'first-turnover-offline')
 desc,actual_edits,lengths=inspect(out);assert len(actual_edits)==10 and set(lengths.values())=={END}
 aaf_words=0
 for source in rr['embedded_sources']:
  aid,=source['original_asset_ids'];native=raw_by_asset[aid];lo=source['original_start_native_sample'];hi=source['original_out_exclusive_native_sample']
  actual=desc[source['name']];assert actual['pcm']==native[lo*3:hi*3] and actual['rate']==source_frames[aid][0] and actual['ch']==1 and actual['bits']==24
  aaf_words+=hi-lo
 for e in rr['edit_map']:
  ln,idx,physical,orig,record,n,derived,aid=edits[e['clip_id']];actual=actual_edits[e['aaf_track_number'],e['aaf_item_index']]
  assert (actual['record'],actual['length'],actual['native_start'])==(record,n,e['embedded_source_in_native_sample'])
  assert e['source_in_sample']==derived and e['available_before_native_samples']>=BEFORE and e['available_after_native_samples']>=BEFORE
 if os.environ.get('KIMO_VERIFY_PYAAF2')=='1':verify_pyaaf2(out,rr,actual_edits,d)
 back=d/'return';re=c('ingest_verified_embedded_sound_aaf',path=str(out),expected_sha256=sha(out.read_bytes()),dest_dir=str(back),native_phase=True,canvas_width=64,canvas_height=64);assert re['edits']==10
 c('load_project',path=str(back/'sound.kimo'));assert planar(samples(c,'mix',END))==planar(mix)
 assert not list(d.glob('.kimo-recorder-channels-*'))
 summary=dict(guide_cuts=5,alternate_edits=10,exact_whole_guide_words=r['native_guide_words_matched'],exact_native_alternate_words=words,
           native_rates=[48000,96000],record_samples=END,source_oracle_max_error=worst,guide_original_and_package_offline=True,
           all_tracks_initially_muted=True,solo_and_crop_exact=True,AAF_native_words_exact=aaf_words,AAF_return_mix_exact=True,AAF_sha256=sha(out.read_bytes()),refusals=refusals)
 print(json.dumps(summary));return summary,m,lane_signals,mix

if __name__=='__main__':
 exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
 with tempfile.TemporaryDirectory(prefix='kimo-production-guide-matchback-') as tmp,Kimo(str(exe),timeout=180) as k:proof(k,Path(tmp))

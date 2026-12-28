"""Verified field recorder channel expansion: independently authored RF64
PCM24 + actual shuffled iXML input identities -> native editable mic lanes.
Signals are original deterministic nonmusical PCM words, not recordings/music.
"""
import json,os,struct,tempfile,math,subprocess
from pathlib import Path
import xml.etree.ElementTree as ET
from production_bwf_stdio import wave,bext,track_xml,decode,ff,sha
from native_pcm_clock_stdio import oracle,kernel,planar,samples,maximum,F32
from surround_master_stdio import Kimo,refused,ROOT
REF=(1<<32)-6
SRC_FRAMES=49649
RATE=96000
START=301
RECORD=41
COUNT=11438
BEFORE=129
AFTER=130
RECORD_COUNT=COUNT//2
END=RECORD+RECORD_COUNT
DAY="2026-12-27"
TRACKS={1:(2,"Mix L","L-MIX"),2:(4,"Mix R","R-MIX"),3:(9,"Boom α","ISO"),4:(6,"Lav R","ISO")}
CH=[{"interleave_index":3,"recorder_channel_index":9,"output_file_uid":"DERIVED-BOOM-001","output_originator_reference":"BOOM_REF_1"},
    {"interleave_index":1,"recorder_channel_index":2},
    {"interleave_index":4,"recorder_channel_index":6,"output_file_uid":"DERIVED-LAV-002","output_originator_reference":"LAV_REF_2"},
    {"interleave_index":2,"recorder_channel_index":4}]

def raw_pcm(frames):
 # Deliberately asymmetric, low-level, independent channel signatures,
 # with one physical impulse per recorder column. No limiter is engaged.
 words=[]
 for i in range(frames):
  for ch in range(4):
   val=((i*(11307+ch*527)+ch*39971)%(1<<20))-(1<<19)
   if i in (301+101*ch,301+303*ch):val=(ch+1)*161371
   words.append(val)
 return b''.join(x.to_bytes(3,'little',signed=True) for x in words)

def physical_words(raw,physical):
 return b''.join(raw[i+3*(physical-1):i+3*physical] for i in range(0,len(raw),12))

def source_oracle(raw,physical,start,count,rate,h):
 mono=[int.from_bytes(x,'little',signed=True)/8388608*math.sqrt(.5) for x in [raw[i:i+3] for i in range(0,len(raw),3)]]
 v=[(x,x) for x in mono]
 return oracle(v,h,start,count,rate)

def check_mono(path,expected,source,track,rate,ref,frames):
 row,selection=track
 chunks=decode(path.read_bytes())
 assert chunks[b'data']==expected and ff(path)==expected
 assert struct.unpack('<HHIIHH',chunks[b'fmt '])==(1,1,rate,rate*3,3,24)
 assert struct.unpack('<I',chunks[b'fact'])[0]==frames
 b=chunks[b'bext'];assert struct.unpack_from('<QH',b,338)==(ref,2)
 origin=selection.get('output_originator_reference')
 assert b[288:320].rstrip(b'\x00')==(origin.encode() if origin else b'')
 assert b[348:412]==bytes(64) and struct.unpack_from('<5H',b,412)==(0x7fff,)*5
 assert b[:288]==bext(REF,rate)[:288] and b[320:338]==bext(REF,rate)[320:338]
 assert b[602:]==bext(REF,rate)[602:]+f"A=PCM,F={rate},W=24,M=mono,T=Kimo native channel extraction\r\n".encode()
 xml=ET.fromstring(chunks[b'iXML'])
 assert xml.findtext('FILE_UID')==selection.get('output_file_uid')
 assert xml.findtext('HISTORY/PARENT_UID')=='ORIG-RECORDING-UID'
 assert xml.findtext('HISTORY/PARENT_FILENAME')==source.name and xml.findtext('HISTORY/ORIGINAL_FILENAME')==path.name
 assert xml.findtext('BEXT/BWF_ORIGINATOR_REFERENCE')==origin
 assert xml.find('LOUDNESS') is None and xml.findtext('NOTE')=='Boom & Lav <check>'
 assert xml.findtext('USER/AUDIO_RECORDER_SERIAL_NUMBER')=='TEST-0001'
 assert xml.findtext('PROJECT')=='Original technical fixture' and xml.findtext('SCENE')=='42A' and xml.findtext('TAKE')=='7'
 assert xml.findtext('SPEED/TIMECODE_RATE')=='30000/1001' and xml.findtext('SPEED/TIMECODE_FLAG')=='DF'
 for lo,hi in [('SPEED/TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_LO','SPEED/TIMESTAMP_SAMPLES_SINCE_MIDNIGHT_HI'),('BEXT/BWF_TIME_REFERENCE_LOW','BEXT/BWF_TIME_REFERENCE_HIGH')]:
  assert (int(xml.findtext(hi))<<32)|int(xml.findtext(lo))==ref
 assert xml.findtext('TRACK_LIST/TRACK_COUNT')=='1'
 tracks=xml.findall('TRACK_LIST/TRACK');assert len(tracks)==1;t=tracks[0]
 logical,name,function=TRACKS[row['source_interleave_index']]
 assert (t.findtext('CHANNEL_INDEX'),t.findtext('INTERLEAVE_INDEX'),t.findtext('NAME'),t.findtext('FUNCTION'))==(str(logical),'1',name,function)
 return chunks

def verify_package(c,d,src,original,raw,args,rate,start,count,before,after,record,tag):
 ratio=rate//48000;record_count=count//ratio
 dest=d/tag;result=c('expand_production_bwf_channels',dest_dir=str(dest),**args)
 manifest=json.loads((dest/'sound-map.json').read_text());proj=json.loads((dest/'sound.kimo').read_text())
 assert result['original_bwf_byte_exact'] and result['relative_pinned_channels'] and result['all_tracks_initially_muted'] and not result['project_changed'] and not result['source_pcm_transcoded']
 assert result['native_rate']==rate and result['record_rate']==48000 and result['record_start_sample']==record and result['record_out_exclusive_sample']==record+record_count
 assert result['manifest_sha256']==sha((dest/'sound-map.json').read_bytes()) and result['project_sha256']==sha((dest/'sound.kimo').read_bytes())
 assert manifest['schema']=='kimo.verified-production-sound-expansion.1' and manifest['source_original_filename']==src.name
 assert manifest['record_day']==DAY and int(manifest['reviewed_record_zero_native_sample'])==int(args['record_zero_bwf_sample'])
 assert manifest['project_schema_version']>=24 and proj['kimo']['schema_version']>=24 and (dest/'original.wav').read_bytes()==original
 assert manifest['source_metadata']['pcm_sha256']==sha(raw)
 first=start-before;last=start+count+after;frames=last-first
 ex=raw[first*12:last*12];assert manifest['selected_interleaved_handle_pcm_sha256']==sha(ex)
 channels=manifest['channels'];assert len(channels)==len(args['channels'])
 ref=int(manifest['source_metadata']['bwf']['time_reference_samples'])+first
 by_phys={}
 for row,sel,t in zip(channels,args['channels'],proj['tracks']):
  physical=row['source_interleave_index'];recorder=row['source_recorder_channel_index']
  assert (physical,recorder)==(sel['interleave_index'],sel['recorder_channel_index'])
  assert (row['derived_interleave_index'],row['derived_recorder_channel_index'])==(1,recorder)
  assert row['derived_time_reference_native_samples']==ref and row['sample_frames']==frames
  assert (row['clip_source_in_native_sample'],row['clip_source_out_exclusive_native_sample'])==(before,before+count)
  assert (row['record_start_sample'],row['record_out_exclusive_sample'])==(record,record+record_count)
  p=dest/row['wav'];assert p.parent==dest/'media' and p.name==f'channel-{physical:02}.wav' and row['wav_sha256']==sha(p.read_bytes())
  expected=physical_words(ex,physical);assert row['native_pcm_sha256']==sha(expected)
  check_mono(p,expected,src,(row,sel),rate,ref,frames);by_phys[physical]=expected
  assert t['muted'] and not t['locked'] and not t['solo'] and t['id']==row['track_id'] and row['track_name']==t['name']
  clip,=t['clips'];assert clip['id']==row['clip_id'] and clip['audio']['native_pcm_clock']['rate']==rate and clip['audio']['native_pcm_clock']['channels']==1
  assert clip['audio']['native_pcm_clock']['sha256']==row['wav_sha256']
  pin=proj['editorial']['pinned_media'][row['asset_id']]
  assert pin['sha256']==row['wav_sha256'] and proj['assets'][row['asset_id']]['path']==row['wav']
 if len(by_phys)==4:
  reinterleaved=b''.join(by_phys[i][j:j+3] for j in range(0,frames*3,3) for i in range(1,5))
  assert reinterleaved==ex
 assert result['native_pcm_words_verified']==frames*len(channels)
 return dest,manifest

def native_multicam_handoff(c,d,m48,dest48,raw48):
 # Independent W27 native PCM48 BWF files enter the *separate* reviewed
 # multicam recorder-clock workflow as pinned original media. The editable
 # top-level native_phase project certificate is not carried into a group.
 c('new_project',width=32,height=32,fps=25)
 cams=[]
 for i in range(2):
  pix=d/f'multicam-{i}.rgb';mov=d/f'multicam-{i}.mov'
  pix.write_bytes(bytes((x+y*7+t*19+i*57+ch*31)%256 for t in range(12) for y in range(32) for x in range(32) for ch in range(3)))
  subprocess.run(['ffmpeg','-v','error','-nostdin','-f','rawvideo','-pixel_format','rgb24','-video_size','32x32','-framerate','25','-i',str(pix),'-an','-c:v','png','-threads:v','1','-video_track_timescale','25000',str(mov)],check=True)
  cams.append(c('import_media',path=str(mov))['asset_id'])
 sound_files=[dest48/q['wav'] for q in m48['channels']]
 sound_ids=[c('import_media',path=str(q))['asset_id'] for q in sound_files]
 c('pin_original_media',asset_ids=cams+sound_ids)
 record_in,record_out=1920,7680
 source_in=record_in-m48['channels'][0]['record_start_sample'];n=record_out-record_in
 req=dict(record_in_frame=1,record_out_frame=4,cameras=[
  dict(role='cam_a',asset_id=cams[0],record_in_frame=0,record_out_frame=3,source_in_frame=1),
  dict(role='cam_b',asset_id=cams[1],record_in_frame=2,record_out_frame=5,source_in_frame=2)],
  sound=[dict(role=f"recorder_{q['source_recorder_channel_index']}",asset_id=aid,source_in_sample=source_in) for aid,q in zip(sound_ids,m48['channels'])],
  picture_segments=[dict(angle=0,record_in_frame=1,record_out_frame=3),dict(angle=1,record_in_frame=3,record_out_frame=4)])
 prior=c('get_project');plan=c('plan_native_multicam_assembly',**req)
 assert not plan['applied'] and c('get_project')==prior
 report=c('apply_native_multicam_assembly',expected_plan_sha256=plan['plan_sha256'],**req)
 assert report['applied'] and report['native_source_proof']=='private_sha256_snapshot_v1' and not report['automatic_sync_inferred']
 assert (report['record_in_sample'],report['record_out_sample'],report['sound_samples'])==(record_in,record_out,n)
 assert [(q['source_in_sample'],q['source_out_sample']) for q in report['fixed_audio_clips']]==[(source_in,source_in+n)]*2
 native=samples(c,'mix',record_out);assert all(x==0 for q in native[:record_in] for x in q)
 # Independent raw-word oracle, plus FFmpeg's standard mono->stereo
 # constant-power conversion (its rounding can differ by one FLOAT32 ULP).
 refs=[source_oracle(physical_words(raw48,q['source_interleave_index']),q['source_interleave_index'],7+source_in,n,48000,[]) for q in m48['channels']]
 want=[tuple(F32(x+y) for x,y in zip(a,b)) for a,b in zip(*refs)]
 error=maximum(native[record_in:],want);assert error<6e-8,error
 # Independent native FFmpeg stereo conversion from complete derived BWF
 # (no Kimo decoder), then fixed-anchor exact f32 sum.
 decoded=[]
 for path in sound_files:
  f=subprocess.check_output(['ffmpeg','-v','error','-nostdin','-i',str(path),'-map','0:a:0','-ac','2','-ar','48000','-c:a','pcm_f32le','-f','f32le','-'])
  decoded.append(list(struct.iter_unpack('<ff',f))[source_in:source_in+n])
 ffmix=[tuple(F32(x+y) for x,y in zip(a,b)) for a,b in zip(*decoded)]
 fferror=maximum(native[record_in:],ffmix);assert fferror<6e-8,fferror
 return dict(record_samples=[record_in,record_out],source_in_sample=source_in,source_frames=n,native_raw_words=2*n,raw_word_oracle_max_error=error,ffmpeg_stereo_oracle_max_error=fferror,ffmpeg_stereo_exact=planar(native[record_in:])==planar(ffmix),separate_reviewed_clock=True)

def proof(k,d):
 c=k.call;c('new_project',width=64,height=64,fps=25);prior=c('get_project')
 raw=raw_pcm(SRC_FRAMES);src=d/'location poly.wav';original=wave(raw,reference=REF,ixml=track_xml(REF),channels=4,rf64=True);src.write_bytes(original)
 args=dict(source_path=str(src),expected_sha256=sha(original),channels=CH,start_sample=START,sample_frames=COUNT,handle_before=BEFORE,handle_after=AFTER,
           record_day=DAY,record_zero_bwf_sample=str(REF+START-2*RECORD),picture_rate_num=25,picture_rate_den=1,canvas_width=64,canvas_height=64)
 dest,m=verify_package(c,d,src,original,raw,args,RATE,START,COUNT,BEFORE,AFTER,RECORD,'complete-expansion')
 assert c('get_project')==prior
 # Real relocation, original recorder file and package's original BWF made
 # unavailable: project plays only extracted native mono WAVs.
 moved=d/'other-workstation';dest.rename(moved);off=d/'original-offline.wav';src.rename(off)
 pkg_orig=moved/'original.wav';pkg_off=moved/'original-offline.wav';pkg_orig.rename(pkg_off)
 c('load_project',path=str(moved/'sound.kimo'));assert all(x==0. for row in samples(c,'mix',END) for x in row)
 h=kernel();worst=0.;selected={}
 for row in m['channels']:
  expected=source_oracle(physical_words(raw,row['source_interleave_index']),row['source_interleave_index'],START,RECORD_COUNT,RATE,h)
  got=samples(c,row['clip_id'],RECORD_COUNT);worst=max(worst,maximum(got,expected));selected[row['clip_id']]=got
  c('set_track',track_id=row['track_id'],solo=True)
  audition=samples(c,'mix',END)
  assert all(x==0. for q in audition[:RECORD] for x in q)
  assert planar(audition[RECORD:])==planar(got)
  c('set_track',track_id=row['track_id'],solo=False)
 assert worst<6e-8,worst
 row=m['channels'][0];c('trim_clip',clip_id=row['clip_id'],in_point=(BEFORE+2*13)/RATE,duration=(RECORD_COUNT-13)/48000)
 assert planar(samples(c,row['clip_id'],RECORD_COUNT-13))==planar(selected[row['clip_id']][13:]);c('undo')
 # Explicit mix selection, no hidden mic blend. Certified W26 AAF handoff
 # retains native PCM from the derived BWF, with actual 129-sample handles.
 for row in m['channels']:c('set_track',track_id=row['track_id'],muted=False)
 mix=samples(c,'mix',END)
 out=d/'channel-expansion.aaf';r=c('export_aaf',path=str(out),audio_post=True,embedded_handles=129)
 assert r['clips']==4 and r['verified_embedded_essence']
 from embedded_audio_aaf_stdio import inspect
 edesc,eedits,elengths=inspect(out);assert len(edesc)==len(eedits)==4 and set(elengths.values())=={END}
 for ed in eedits.values():assert ed['native_start']==129 and ed['length']==RECORD_COUNT
 pkg_off.rename(pkg_orig);moved.rename(d/'expanded-package-offline')
 re=d/'post-return';c('ingest_verified_embedded_sound_aaf',path=str(out),expected_sha256=sha(out.read_bytes()),dest_dir=str(re),native_phase=True,canvas_width=64,canvas_height=64)
 c('load_project',path=str(re/'sound.kimo'));assert planar(samples(c,'mix',END))==planar(mix)
 # 48k subset: native direct PCM, exact odd mono RIFF pad and no accidental
 # mapping from recorder numbers to physical column ordinals.
 c('new_project',width=64,height=64,fps=25)
 raw48=raw_pcm(16000);src48=d/'subset48.wav';ref48=123456
 original48=wave(raw48,reference=ref48,rate=48000,ixml=track_xml(ref48,rate=48000),channels=4,rf64=False);src48.write_bytes(original48)
 args48=args|dict(source_path=str(src48),expected_sha256=sha(original48),channels=[CH[3],CH[2]],start_sample=7,sample_frames=12001,handle_before=0,handle_after=0,record_zero_bwf_sample=str(ref48+2))
 dest48,m48=verify_package(c,d,src48,original48,raw48,args48,48000,7,12001,0,0,5,'subset-48')
 c('load_project',path=str(dest48/'sound.kimo'))
 for row in m48['channels']:
  expect=source_oracle(physical_words(raw48,row['source_interleave_index']),row['source_interleave_index'],7,12001,48000,h)
  assert planar(samples(c,row['clip_id'],12001))==planar(expect)
 handoff=native_multicam_handoff(c,d,m48,dest48,raw48)
 # The embedded sound export must reject contradictory native PCM fact
 # metadata. This is not the expansion refusal below: it is a separate
 # original imported as ordinary legacy audio then full-file pinned.
 c('new_project',width=64,height=64,fps=25)
 corrupt=d/'bad-mono-fact.wav';payload=bytearray((dest48/m48['channels'][0]['wav']).read_bytes())
 pos=payload.index(b'fact')+8;payload[pos:pos+4]=struct.pack('<I',12002);corrupt.write_bytes(payload)
 aid=c('import_media',path=str(corrupt))['asset_id'];c('pin_original_media',asset_ids=[aid])
 c('add_audio_clip',asset_id=aid,start=0,duration=1920/48000)
 bad_aaf=d/'bad-fact.aaf';state=c('get_project')
 refused(lambda:c('export_aaf',path=str(bad_aaf),audio_post=True,embedded_handles=0),'embedded original fact sample count differs')
 assert not bad_aaf.exists() and c('get_project')==state
 # Every refused package leaves the current project and destination intact.
 c('new_project',width=64,height=64,fps=25);state=c('get_project');off.rename(src);bad=d/'never';negatives=0
 def deny(opts,phrase):
  nonlocal negatives
  refused(lambda:c('expand_production_bwf_channels',dest_dir=str(bad),**opts),phrase)
  assert not bad.exists() and c('get_project')==state;negatives+=1
 deny(args|{'expected_sha256':'0'*64},'reviewed production recording full SHA256')
 occupied=d/'occupied';occupied.mkdir();(occupied/'keep').write_bytes(b'prior')
 refused(lambda:c('expand_production_bwf_channels',dest_dir=str(occupied),**args),'already exists');assert list(occupied.iterdir())==[occupied/'keep'];negatives+=1
 deny(args|{'channels':[CH[0]|{'recorder_channel_index':2}]},'disagrees with actual physical iXML')
 deny(args|{'channels':[CH[0],CH[0]]},'duplicate selected physical')
 deny(args|{'channels':[CH[0],CH[3]|{'output_file_uid':'DERIVED-BOOM-001'}]},'distinct from source and every other output')
 deny(args|{'channels':[CH[0]|{'output_file_uid':'ORIG-RECORDING-UID'}]},'must differ')
 deny(args|{'channels':[CH[0]|{'output_originator_reference':'ORIG-TAKE-123'}]},'distinct from source')
 deny(args|{'record_zero_bwf_sample':str(REF+START-2*RECORD+1)},'not exact on 48000 Hz record')
 deny(args|{'sample_frames':COUNT-1},'not exact on 48000 Hz record')
 deny(args|{'handle_before':127},'at least 128 real native FIR handles')
 deny(args|{'handle_after':127},'at least 128 real native FIR handles')
 deny(args|{'start_sample':10},'insufficient native source handle before')
 deny(args|{'sample_frames':SRC_FRAMES},'outside source')
 deny(args|{'record_day':'2026-12-28'},'differs from actual BWF origination date')
 deny(args|{'record_day':'2026-02-30'},'exact valid YYYY-MM-DD')
 deny(args|{'record_zero_bwf_sample':str(REF+START+1)},'precedes reviewed record zero')
 variant=d/'contradiction.wav'
 for xml,why in [(None,'requires actual complete iXML TRACK_LIST'),(track_xml(REF,duplicate=True),'ambiguous iXML'),
                  (track_xml(REF,conflicting=True),'timestamp conflicts'),(track_xml(REF,extra='<FILE_SET><TOTAL_FILES>2</TOTAL_FILES></FILE_SET>'),'unsafe iXML')]:
  payload=wave(raw,reference=REF,ixml=xml,channels=4,rf64=True);variant.write_bytes(payload)
  deny(args|{'source_path':str(variant),'expected_sha256':sha(payload)},why)
 # Source fact mismatch, actual native date boundary and same-stat changed
 # input. User has reviewed each negative full SHA except the stale decoy.
 payload=bytearray(original);pos=payload.index(b'fact')+8;payload[pos:pos+4]=struct.pack('<I',SRC_FRAMES+1);variant.write_bytes(payload)
 deny(args|{'source_path':str(variant),'expected_sha256':sha(payload)},'fact count inconsistent')
 last_ref=RATE*86400-START-COUNT+1;payload=wave(raw,reference=last_ref,ixml=track_xml(last_ref),channels=4,rf64=True);variant.write_bytes(payload)
 deny(args|{'source_path':str(variant),'expected_sha256':sha(payload),'record_zero_bwf_sample':str(last_ref)},'cross recorder day')
 st=src.stat();decoy=bytearray(original);decoy[decoy.index(b'data')+8]^=1;src.write_bytes(decoy);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
 try:deny(args,'full SHA256')
 finally:src.write_bytes(original);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
 link=d/'source-alias.wav'
 try:link.symlink_to(src)
 except (OSError,NotImplementedError):pass
 else:deny(args|{'source_path':str(link)},'regular non-symlink')
 if hasattr(os,'mkfifo'):
  fifo=d/'source-special.wav';os.mkfifo(fifo);deny(args|{'source_path':str(fifo)},'regular non-symlink')
 assert not list(d.glob('.kimo-recorder-channels-*')) and src.read_bytes()==original
 summary=dict(native_rates=[48000,96000],selected_physical_recorder_order=[(q['interleave_index'],q['recorder_channel_index']) for q in CH],
              native_96_words_exact=(BEFORE+COUNT+AFTER)*4,native_48_subset_words_exact=24002,source_hash=sha(original),metadata_and_lineage_exact=True,
              native_time_reference_high_word_carry=True,mono_odd_padding_exact=True,source_oracle_max_error=worst,record_start=RECORD,record_frames=RECORD_COUNT,
              initial_all_tracks_muted=True,solo_audition_exact=True,offline_portable=True,AAF_rehandoff_exact=True,AAF_return_sha256=sha(out.read_bytes()),strict_AAF_fact_refused=True,native_multicam_handoff=handoff,refusals=negatives+1)
 print(json.dumps(summary));return summary,mix,selected,m

if __name__=='__main__':
 exe=Path(os.environ.get("KIMO_BIN",ROOT/"target/release/kimo-mcp")).resolve()
 with tempfile.TemporaryDirectory(prefix='kimo-production-expansion-') as t,Kimo(str(exe),timeout=180) as k:proof(k,Path(t))

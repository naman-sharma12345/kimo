"""Foreign pyaaf2 AAF -> native portable editable sound-post project.
Source fixture is independently authored (see helper and SHA manifest), not
Kimo's writer. All technical sample words deterministic, no music.
"""
import base64,json,os,shutil,struct,subprocess,tempfile,wave
from pathlib import Path
from embedded_aaf_foreign_fixture import RATE,END,SOURCES,LANES,words,sha
from embedded_audio_aaf_stdio import inspect,Compound,aaf_class,UTF
from surround_master_stdio import Kimo,refused,ROOT

FIXTURE=ROOT/'tests'/'data'/'foreign_embedded_sound.aaf'
REFERENCE=ROOT/'tests'/'data'/'foreign_embedded_sound.json'
f32=lambda x:struct.unpack('<f',struct.pack('<f',x))[0]

def wav_payload(p,s):
 b=p.read_bytes();assert b[:4]==b'RIFF' and b[8:12]==b'WAVE' and struct.unpack_from('<I',b,4)[0]+8==len(b)
 assert b[12:16]==b'fmt ' and struct.unpack_from('<I',b,16)[0]==16
 assert struct.unpack_from('<HHIIHH',b,20)==(1,s['ch'],48000,48000*s['ch']*(s['bits']//8),s['ch']*(s['bits']//8),s['bits'])
 assert b[36:40]==b'data';n=struct.unpack_from('<I',b,40)[0];assert len(b)==44+n+n%2
 return b[44:44+n]

def decode(path):
 b=subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-ac','2','-ar','48000','-f','f32le','-'])
 return struct.unpack('<'+'f'*(len(b)//4),b)

def planar(v):
 return b''.join(struct.pack('<f',x) for ch in range(2) for x in v[ch::2])

def gain(g,i):
 if g is None:return 1.
 if 'constant' in g:return g['constant']
 keys=g['sample_gain_points']
 for (a,v),(b,w) in zip(keys,keys[1:]):
  if a<=i<b:return v+(w-v)*(i-a)/(b-a) if g['linear'] else v
 return keys[-1][1]

def samples(c,target,end=None,stage='post_mix'):
 args=dict(target=target,stage=stage,format='base64_f32le')
 if end is not None:args['end']=end/RATE
 out=c('read_samples',**args);b=base64.b64decode(out['data']);assert sha(b)==out['hash'];return b,out['n_samples']

def patch_variant(d,raw,old,new,name,count=None):
 n=raw.count(old)
 if count is not None:assert n==count,(name,n)
 assert n>0 and len(old)==len(new)
 p=d/name;p.write_bytes(raw.replace(old,new,1));return p

def patch_stream(raw,f,node,offset,replacement):
 # Map actual CFB logical-stream positions to file sectors, including
 # mini-FAT. No raw PCM search or assumed contiguous property bytes.
 ent=f.entries[node];old=f.stream(node)[offset:offset+len(replacement)];assert len(old)==len(replacement)
 corrupt=bytearray(raw)
 def follow(table,start,skip):
  for _ in range(skip):start=table[start]
  return start
 for i,b in enumerate(replacement):
  pos=offset+i
  if ent['size']<f.cutoff:
   mini=follow(f.minifat,ent['start'],pos//f.ms);mpos=mini*f.ms+pos%f.ms
   sector=follow(f.fat,f.entries[0]['start'],mpos//f.ss);physical=(sector+1)*f.ss+mpos%f.ss
  else:
   sector=follow(f.fat,ent['start'],pos//f.ss);physical=(sector+1)*f.ss+pos%f.ss
  assert corrupt[physical]==old[i];corrupt[physical]=b
 return corrupt

def patch_property(raw,f,obj,pid,replacement):
 keys=list(f.props(obj));assert pid in keys and len(replacement)==len(f.props(obj)[pid][1])
 offset=4+6*len(keys)+sum(len(f.props(obj)[k][1]) for k in keys[:keys.index(pid)])
 return patch_stream(raw,f,f.children(obj)['properties'],offset,replacement)

def strong_set(f,parent,pid,actual_pid):
 # Independent index oracle: validate actual search-key bytes, not just the
 # local child storage names. Parameter.Definition (4C01) is the unique
 # property even in pyaaf2's 1B01-labelled Parameters set.
 form,name=f.props(parent)[pid];assert form==0x3a
 index=f.children(parent)[UTF(name)+' index'];b=f.stream(index)
 count,_,_,key_pid,width=struct.unpack_from('<IIIHB',b);stride=width+8
 assert width in (16,32) and len(b)==15+count*stride
 children=f.vector(parent,pid);assert len(children)==count
 keys=[]
 for i,child in enumerate(children):
  off=15+i*stride;assert struct.unpack_from('<I',b,off+4)[0]==1
  key=b[off+8:off+stride];assert f.data(child,actual_pid)==key
  keys.append(key)
 assert len(set(keys))==count
 assert key_pid==actual_pid or (pid==0x0b03 and key_pid==0x1b01 and actual_pid==0x4c01)
 return index,b,stride,keys

def set_index_mutations(f,content,dictionary):
 md=f.child(0,1);group=next(i for i,e in enumerate(f.entries) if e is not None and e['kind']==1 and f.cls(i)==aaf_class(0x0a))
 identity_sets=(
  ('mobs',content,0x1901,0x4401),('essence-data',content,0x1902,0x2701),
  ('operation-dictionary',dictionary,0x2603,0x1b01),('gain-parameters',group,0x0b03,0x4c01),
  ('metadictionary-class',md,0x0003,0x0005))
 cases=[]
 for name,parent,pid,actual_pid in identity_sets:
  index,b,stride,keys=strong_set(f,parent,pid,actual_pid);assert keys
  assert bytes([keys[0][0]^0x80])+keys[0][1:] not in keys
  cases.append((name+'-search-key',index,23,bytes([keys[0][0]^0x80]),'strong set index search key differs'))
  if name=='mobs':
   assert len(keys)>1
   cases.extend([
    ('duplicate-search-key',index,23+stride,keys[0],'duplicate strong set index key'),
    ('duplicate-local-key',index,15+stride,b[15:19],'duplicate strong set index key'),
    ('reference-count',index,19,struct.pack('<I',2),'strong set index reference count'),
    ('short-declared-count',index,0,struct.pack('<I',len(keys)-1),'strong set index count/length mismatch'),
    ('wrong-identity-pid',index,12,struct.pack('<H',0x4402),'invalid strong set index identity property/width'),
    ('wrong-identity-width',index,14,b'\x10','invalid strong set index identity property/width')])
 assert len(cases)==11
 return cases

def proof(k,d):
 c=k.call;c('new_project',width=64,height=64,fps=25);prior=c('get_project')
 ref=json.loads(REFERENCE.read_text());source=d/'foreign.aaf';raw=FIXTURE.read_bytes();assert sha(raw)==ref['fixture_sha256'];source.write_bytes(raw)
 # Independent CFB reader sees correct standard gain UUID, actual foreign
 # descriptors and all source data before Kimo ever opens the input.
 foreign_src,foreign_edits,foreign_lanes=inspect(source)
 assert len(foreign_src)==3 and len(foreign_edits)==4 and set(foreign_lanes.values())=={END}
 assert set(x['aaf_name'] for x in ref['sources'])==set(foreign_src)
 for s in ref['sources']:assert foreign_src[s['aaf_name']]['pcm']==words(s)
 dest=d/'package';call=lambda file,out,**kw:c('ingest_verified_embedded_sound_aaf',path=str(file),expected_sha256=sha(file.read_bytes()),dest_dir=str(out),**kw)
 bad=d/'never';refused(lambda:c('ingest_verified_embedded_sound_aaf',path=str(source),expected_sha256='0'*64,dest_dir=str(bad)),'SHA256 mismatch');assert not bad.exists()
 report=call(source,dest,canvas_width=64,canvas_height=64)
 assert report['native_pcm_verified'] and report['relative_pinned_sources'] and not report['project_changed']
 assert (report['sources'],report['lanes'],report['edits'],report['sequence_out_exclusive_sample'])==(3,3,4,END)
 assert (report['picture_rate_num'],report['picture_rate_den'])==(25,1)
 assert report['sound_out_exclusive_sample']==11098 and report['trailing_filler_samples']==END-11098
 assert c('get_project')==prior
 assert (dest/'source.aaf').read_bytes()==raw and sha((dest/'sound.kimo').read_bytes())==report['project_sha256']
 assert sha((dest/'sound-map.json').read_bytes())==report['manifest_sha256']
 manifest=json.loads((dest/'sound-map.json').read_text());assert manifest['timecode_start_frames']==90000 and not manifest['timecode_drop_frame'] and manifest['composition_mob_id']==ref['composition_mob_id']
 sources={}
 for row in manifest['sources']:
  i,s=next((i,s) for i,s in enumerate(ref['sources']) if s['file_mob_id']==row['file_mob_id'])
  p=dest/row['wav'];assert p.parent==dest/'media' and p.name.startswith('source-')
  assert row['aaf_name']==s['aaf_name'] and row['file_slot_id']==s['file_slot_id']
  assert sha(p.read_bytes())==row['wav_sha256'] and wav_payload(p,s)==words(s) and row['pcm_sha256']==sha(words(s))
  sources[i]=row
 assert len(sources)==3 and not (d/'escape-radio.PHYS').exists()
 manifest_edits={(e['aaf_physical_track'],e['aaf_item_index']):e for e in manifest['edits']}
 assert len(manifest_edits)==4
 for lane in ref['lanes']:
  for e in lane['edits']:
   r=manifest_edits[lane['physical'],e['item_index']];s=sources[e['source']]
   assert r['asset_id']==s['asset_id'] and r['master_mob_id']==ref['sources'][e['source']]['master_mob_id'] and r['master_slot_id']==ref['sources'][e['source']]['master_slot_id']
   assert (r['record_start_sample'],r['record_out_exclusive_sample'],r['source_in_sample'],r['source_out_exclusive_sample'])==(e['at'],e['at']+e['length'],e['start'],e['start']+e['length'])
   assert r['gain']==e['gain']
 # Relocate everything, make original incoming AAF unavailable. Exact raw
 # source bytes and actual project playback must survive portable references.
 moved=d/'different-workstation';dest.rename(moved);source.rename(d/'offline-original.aaf')
 c('load_project',path=str(moved/'sound.kimo'))
 project=c('get_project');assert project['fps']==25 and len(project['tracks'])==4 and len(project['assets'])==3
 extent=project['tracks'][-1];assert not extent['locked'] and extent['muted'] and extent['clips'][0]['id']==report['silent_extent_carrier_clip_id']
 for s in sources.values():
  asset=project['assets'][s['asset_id']];assert asset['path']==s['wav'] and project['editorial']['pinned_media'][s['asset_id']]['sha256']==s['wav_sha256']
 independent={i:decode(moved/row['wav']) for i,row in sources.items()};want=[0.]*(END*2);edit_words=0
 for lane in ref['lanes']:
  for e in lane['edits']:
   r=manifest_edits[lane['physical'],e['item_index']];pcm=independent[e['source']][e['start']*2:(e['start']+e['length'])*2]
   source_words,n=samples(c,'clip:'+r['clip_id'],e['length'],'source');assert n==e['length'] and source_words==planar(pcm)
   edit_words+=len(pcm)
   for i in range(e['length']):
    g=f32(gain(e['gain'],i));at=(e['at']+i)*2
    for ch in range(2):want[at+ch]=f32(want[at+ch]+f32(g*pcm[i*2+ch]))
 mix,n=samples(c,'mix',END);assert n==END
 independent_mix=planar(want);vals=struct.unpack('<'+'f'*(END*2),mix);oracle=struct.unpack('<'+'f'*(END*2),independent_mix)
 error=max(abs(a-b) for a,b in zip(vals,oracle));assert error<5e-8,error
 assert all(v==0. for v in vals[11098:END]) and all(v==0. for v in vals[END+11098:]),'tail must be actual digital silence'
 # Editable gain and subsequent save/reload, not a baked flattened mix.
 first=manifest_edits[1,1]['clip_id'];c('set_audio',clip_id=first,volume=.25);changed,_=samples(c,'mix',END);assert changed!=mix;c('undo');assert samples(c,'mix',END)[0]==mix
 save=moved/'editorial-reload.kimo';c('save_project',path=str(save));c('new_project',width=64,height=64,fps=25);c('load_project',path=str(save));assert samples(c,'mix',END)[0]==mix
 # Real AAF re-export of the reopened project, then direct verified ingest.
 reexport=d/'new-standard.aaf';c('export_aaf',path=str(reexport),audio_post=True,embedded_handles=103)
 _,re_edits,_=inspect(reexport);assert len(re_edits)==4
 reroot=d/'roundtrip';rr=call(reexport,reroot);assert rr['edits']==4 and rr['sequence_out_exclusive_sample']==END
 c('load_project',path=str(reroot/'sound.kimo'));assert samples(c,'mix',END)[0]==mix
 # Refuse unsupported inputs without partial output, regardless of fresh pin.
 raw_path=d/'offline-original.aaf';before=c('get_project');occupied=d/'occupied';occupied.mkdir();(occupied/'sentinel').write_bytes(b'prior')
 refused(lambda:call(raw_path,occupied),'exists');assert list(occupied.iterdir())==[occupied/'sentinel'] and (occupied/'sentinel').read_bytes()==b'prior'
 stream_name=b'U'+('Data-2702\0').encode('utf-16le');variant=patch_variant(d,raw,stream_name,b'B'+stream_name[1:],'big-endian.aaf',3)
 refused(lambda:call(variant,bad),'big-endian');assert not bad.exists()
 # Malformed actual descriptor and contradictory standard gain dictionary
 # declarations, each independently patched at its actual CFB property
 # offset with a newly reviewed full-input SHA.
 target=struct.pack('<I',384000);f=Compound(raw_path);head=f.child(0,2);content=f.child(head,0x3b03);dictionary=f.child(head,0x3b04)
 m=next(m for m in f.vector(content,0x1901) if f.cls(m)==aaf_class(0x37) and f.data(f.child(m,0x4701),0x3d09)==target)
 descriptor=f.child(m,0x4701)
 malformed=d/'bad-descriptor.aaf';malformed.write_bytes(patch_property(raw,f,descriptor,0x3d09,struct.pack('<I',383999)))
 refused(lambda:call(malformed,bad),'byte rate mismatch');assert not bad.exists()
 op,=f.vector(dictionary,0x2603);param,=f.vector(dictionary,0x2604)
 form,v=f.props(op)[0x1e01];assert form==2 and len(v)==21
 wrong_kind=v[:5]+bytes.fromhex('0202030100010000060e2b3404010101')
 form,ptype=f.props(param)[0x1f01];assert form==2 and len(ptype)==21
 wrong_type=ptype[:5]+bytes.fromhex('0002100100000000060e2b3401040101')
 for label,obj,pid,replacement,phrase in [
   ('timewarp',op,0x1e02,b'\1','declares unsupported timewarp'),('inputs',op,0x1e07,struct.pack('<I',2),'other than one input'),
   ('wrong-kind',op,0x1e01,wrong_kind,'non-sound data definition'),('wrong-type',param,0x1f01,wrong_type,'non-Rational type')]:
  variant=d/(label+'.aaf');variant.write_bytes(patch_property(raw,f,obj,pid,replacement));refused(lambda:call(variant,bad),phrase);assert not bad.exists()
 prop_form,prop_value=f.props(op)[0x1e09];assert prop_form in (0x12,0x1a)
 idx=f.children(op)[UTF(prop_value)+' index'];idx_bytes=f.stream(idx);assert len(idx_bytes)==25 and idx_bytes[8]==16
 pan_parameter=bytes.fromhex('222396e46722d3118a4c0050040ef7d2')
 variant=d/'non-amplitude-definition.aaf';variant.write_bytes(patch_stream(raw,f,idx,9,pan_parameter));refused(lambda:call(variant,bad),'non-Amplitude parameters');assert not bad.exists()
 # The strong collection index is independently meaningful to an AAF
 # reader: stale/multiple search keys can redirect an apparently valid Mob
 # or definition even when every child property is otherwise unchanged.
 index_cases=set_index_mutations(f,content,dictionary)
 for label,node,offset,replacement,phrase in index_cases:
  variant=d/('set-index-'+label+'.aaf');variant.write_bytes(patch_stream(raw,f,node,offset,replacement))
  refused(lambda:call(variant,bad),phrase);assert not bad.exists()
 # A regular file name cannot authorize reading a different special/reparse
 # object. Symlink privilege varies on Windows; exercise where available.
 extra_refusals=0;fake_dir=d/'directory.aaf';fake_dir.mkdir()
 refused(lambda:c('ingest_verified_embedded_sound_aaf',path=str(fake_dir),expected_sha256=sha(raw),dest_dir=str(bad)),'regular file');extra_refusals+=1;assert not bad.exists()
 symlink=d/'linked-input.aaf'
 try:symlink.symlink_to(raw_path)
 except (OSError,NotImplementedError):pass
 else:
  refused(lambda:c('ingest_verified_embedded_sound_aaf',path=str(symlink),expected_sha256=sha(raw),dest_dir=str(bad)),'regular file');extra_refusals+=1;assert not bad.exists()
 if hasattr(os,'mkfifo'):
  fifo=d/'special.aaf';os.mkfifo(fifo)
  refused(lambda:c('ingest_verified_embedded_sound_aaf',path=str(fifo),expected_sha256=sha(raw),dest_dir=str(bad)),'regular file');extra_refusals+=1;assert not bad.exists()
 # Actual unmodified pyaaf2-authored standard MonoAudioPan / Pan parameter
 # (mono production boom). This is not the legacy mislabeled Amplitude.
 gain_uid=bytes.fromhex('94a82e9d6809d3118a380050040ef7d2');pan_uid=bytes.fromhex('93a82e9d6809d3118a380050040ef7d2')
 pan=ROOT/'tests'/'data'/'foreign_embedded_pan.aaf';assert sha(pan.read_bytes())=='62d37519d94e7d896ce5191e6ca80313398951347dd0fbf42e24ef97bf5abc12'
 refused(lambda:call(pan,bad),'MonoAudioPan');assert not bad.exists()
 # Current project unchanged throughout output failures.
 assert c('get_project')==before
 # Legacy mislabeled gain-bearing AAF only when actual dictionary name is
 # the old craft-aaf label AND sole Amplitude parameter. The newly native
 # emitted AAF uses correct UUID, so make byte-level legacy fixture with
 # precisely its same label/definition and old identity, not genuine Pan.
 newbytes=reexport.read_bytes();assert newbytes.count(gain_uid)>=4
 legacy=d/'legacy-mislabeled-gain.aaf';legacy.write_bytes(newbytes.replace(gain_uid,pan_uid));lr=call(legacy,d/'legacy-compatible');assert lr['edits']==4
 # Refuse actual 96k AAF even when 48k record coordinates are exact; odd
 # native handle phase would otherwise be silently rounded by legacy mixer.
 c('new_project',width=64,height=64,fps=25);hp=d/'high-rate.wav';s=dict(ch=1,bits=24,n=20004,salt=31)
 with wave.open(str(hp),'wb') as w:w.setnchannels(1);w.setsampwidth(3);w.setframerate(96000);w.writeframes(words(s))
 aid=c('import_media',path=str(hp))['asset_id'];c('add_audio_clip',asset_id=aid,start=0,duration=4801/RATE,in_point=1001/RATE);c('pin_original_media',asset_ids=[aid]);high=d/'mixed-rate.aaf';c('export_aaf',path=str(high),audio_post=True,embedded_handles=401)
 refused(lambda:call(high,bad),'48000/1');assert not bad.exists()
 # Pin mutation is refused by real playback after portable project reload.
 c('load_project',path=str(moved/'sound.kimo'));p=moved/sources[0]['wav'];original=p.read_bytes();st=p.stat();decoy=bytearray(original);decoy[44]^=1;p.write_bytes(decoy);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
 try:refused(lambda:samples(c,'mix',END),'content identity mismatch')
 finally:p.write_bytes(original);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
 assert samples(c,'mix',END)[0]==mix
 print(json.dumps(dict(foreign_fixture_sha256=sha(raw),exact_extracted_pcm_words=sum(s['n']*s['ch'] for s in SOURCES),native_48k_selected_stereo_words=edit_words,exact_edits=4,lanes=3,gain_curves=3,trailing_filler_samples=END-11098,mix_frames=n,max_independent_mix_error=error,source_paths_relocated=True,save_reload_and_reexport=True,legacy_mislabeled_gain_compatible=True,standard_pan_refused=True,contradictory_gain_dictionary_refusals=5,strong_set_index_refusals=len(index_cases),regular_input_refusals=extra_refusals,refusals=12+len(index_cases)+extra_refusals,package_manifest_sha256=report['manifest_sha256'])))
 return report,manifest,mix

if __name__=='__main__':
 binary=Path(os.environ.get('KIMO_BIN',str(ROOT/'target'/'release'/('kimo-mcp.exe' if os.name=='nt' else 'kimo-mcp')))).resolve()
 with tempfile.TemporaryDirectory(prefix='kimo-verified-foreign-aaf-') as temp:
  with Kimo(str(binary)) as k:proof(k,Path(temp))

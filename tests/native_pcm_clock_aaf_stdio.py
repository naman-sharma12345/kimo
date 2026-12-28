"""Actual independently authored native48/96 AAF -> editable exact-phase sound
-> embedded handle re-export -> portable reload, with unchanged mixed samples.
"""
import json,os,struct,tempfile,wave
from pathlib import Path
from native_pcm_clock_stdio import (kernel,source96,source48,oracle,planar,
                                    samples,maximum,F32,SHA,SR)
from surround_master_stdio import Kimo,refused,ROOT
from embedded_audio_aaf_stdio import inspect,Compound,aaf_class
from verified_embedded_sound_aaf_stdio import patch_property
FIXTURE=ROOT/'tests'/'data'/'foreign_native_phase_48_96.aaf'
METADATA=FIXTURE.with_suffix('.json')

def wav(p):
 with wave.open(str(p),'rb') as r:
  return r.getframerate(),r.getsampwidth()*8,r.getnchannels(),r.getnframes(),r.readframes(r.getnframes())

def proof(k,d):
 c=k.call;c('new_project',width=64,height=64,fps=25);prior=c('get_project')
 meta=json.loads(METADATA.read_text());raw=FIXTURE.read_bytes();assert SHA(raw)==meta['fixture_sha256'];incoming=d/'independent.aaf';incoming.write_bytes(raw)
 desc,edits,lengths=inspect(incoming);assert len(desc)==len(edits)==2 and set(lengths.values())=={meta['end']}
 a=d/'independent-96.wav';b=d/'independent-48.wav';v=[source96(a),source48(b)];pcm=[wav(p)[4] for p in (a,b)]
 for s,source_pcm in zip(meta['sources'],pcm):
  e=next(e for e in edits.values() if e['source']==s['name'])
  assert (e['native_start'],e['record'],e['length'])==(s['first'],s['record'],s['length'])
  assert desc[s['name']]['rate']==s['rate'] and desc[s['name']]['pcm']==source_pcm
 dest=d/'mixed-portable';fail=d/'never';call=lambda file,out,phase=True:c('ingest_verified_embedded_sound_aaf',path=str(file),expected_sha256=SHA(file.read_bytes()),dest_dir=str(out),native_phase=phase,canvas_width=64,canvas_height=64)
 refused(lambda:call(incoming,fail,False),'48000/1');assert not fail.exists()
 r=call(incoming,dest);assert r['edits']==r['sources']==2 and r['sequence_out_exclusive_sample']==meta['end'] and c('get_project')==prior
 m=json.loads((dest/'sound-map.json').read_text());assert m['schema']=='kimo.verified-embedded-sound-aaf.2' and m['project_schema_version']>=24
 assert (dest/'source.aaf').read_bytes()==raw
 rows={e['aaf_physical_track']:e for e in m['edits']};l={}
 for i,s in enumerate(meta['sources']):
  e=rows[s['physical_track']];row=next(q for q in m['sources'] if q['file_mob_id']==s['file_mob_id'])
  assert (e['source_rate'],e['source_in_sample'],e['source_out_exclusive_sample'])==(s['rate'],s['first'],s['first']+s['length']*(s['rate']//SR))
  l[i]=row;assert wav(dest/row['wav'])==(s['rate'],s['bits'],2,s['frames'],pcm[i])
  assert row['pcm_sha256']==s['pcm_sha256']==SHA(pcm[i])
 # Real offline transfer.
 moved=d/'portable-other-workstation';dest.rename(moved);incoming.rename(d/'incoming-offline.aaf')
 c('load_project',path=str(moved/'sound.kimo'));p=c('get_project');h=kernel();want=[[0.,0.] for _ in range(meta['end'])];worst=0.
 for i,s in enumerate(meta['sources']):
  e=rows[s['physical_track']];clip=next(x for t in p['tracks'] for x in t['clips'] if x['id']==e['clip_id'])
  assert clip['audio']['native_pcm_clock']['rate']==s['rate']
  expected=oracle(v[i],h,s['first'],s['length'],s['rate'])
  got=samples(c,e['clip_id'],s['length']);worst=max(worst,maximum(got,expected))
  for j,q in enumerate(expected):
   for ch in range(2):want[s['record']+j][ch]=F32(want[s['record']+j][ch]+F32(q[ch]*F32(s['gain'])))
 mix=samples(c,'mix',meta['end']);error=maximum(mix,want);assert worst<6e-8 and error<1e-7
 before=c('get_project')
 refused(lambda:c('export_aaf',path=str(fail.with_suffix('.aaf')),audio_post=True,embedded_handles=127),'at least 128');assert not fail.with_suffix('.aaf').exists()
 refused(lambda:c('export_aaf',path=str(fail.with_suffix('.aaf')),audio_post=True),'requires strict embedded AAF');assert not fail.with_suffix('.aaf').exists()
 # Actual original pathname must not be hidden by canonicalization. A
 # symlink to the *same* complete reviewed PCM is still a refused source;
 # a FIFO must be rejected before opening, not block waiting for a writer.
 regular_refusals=0;original=moved/l[0]['wav'];held=original.with_suffix('.held.wav')
 original.rename(held)
 try:
  try:original.symlink_to(held)
  except (OSError,NotImplementedError):pass
  else:
   refused(lambda:c('export_aaf',path=str(fail.with_suffix('.aaf')),audio_post=True,embedded_handles=129),'regular non-symlink file')
   assert not fail.with_suffix('.aaf').exists() and c('get_project')==before;regular_refusals+=1;original.unlink()
  if hasattr(os,'mkfifo'):
   os.mkfifo(original)
   refused(lambda:c('export_aaf',path=str(fail.with_suffix('.aaf')),audio_post=True,embedded_handles=129),'regular non-symlink file')
   assert not fail.with_suffix('.aaf').exists() and c('get_project')==before;regular_refusals+=1;original.unlink()
 finally:
  if original.is_symlink() or original.exists():original.unlink()
  held.rename(original)
 out=d/'native-phase-return.aaf';rr=c('export_aaf',path=str(out),audio_post=True,embedded_handles=129)
 assert rr['verified_embedded_essence'] and rr['clips']==2 and c('get_project')==before
 edesc,eedits,elengths=inspect(out);assert len(eedits)==2 and set(elengths.values())=={meta['end']}
 for i,s in enumerate(meta['sources']):
  dst=next(x for x in eedits.values() if x['record']==s['record'])
  assert dst['native_start']==129 and dst['length']==s['length']
  o=edesc[dst['source']];width=s['bits']//8*2
  lo=s['first']-129;hi=s['first']+s['length']*(s['rate']//SR)+129
  assert o['rate']==s['rate'] and o['pcm']==pcm[i][lo*width:hi*width]
 # Offline entire first package before reimport. No old WAV/AAF paths may
 # resolve. Embedded handles contain all required centred FIR input taps.
 moved.rename(d/'first-portable-offline')
 output=d/'roundtrip-portable';re=call(out,output);assert re['edits']==2
 c('load_project',path=str(output/'sound.kimo'));assert planar(samples(c,'mix',meta['end']))==planar(mix)
 # Native rate metadata contradictions at actual CFB property locations.
 f=Compound(d/'incoming-offline.aaf');head=f.child(0,2);content=f.child(head,0x3b03)
 native=next(mob for mob in f.vector(content,0x1901) if f.cls(mob)==aaf_class(0x37) and f.data(f.child(mob,0x4701),0x3001)==struct.pack('<ii',96000,1))
 descriptor=f.child(native,0x4701);slot,=f.vector(native,0x4403)
 before=c('get_project')
 for label,node,pid,phrase in [('descriptor-rate',descriptor,0x3d03,'descriptor sample and audio sampling clocks disagree'),('file-slot-rate',slot,0x4b01,'file SourceMob slot edit clock differs')]:
  bad=d/(label+'.aaf');bad.write_bytes(patch_property(raw,f,node,pid,struct.pack('<ii',48000,1)))
  refused(lambda:call(bad,fail),phrase);assert not fail.exists() and c('get_project')==before
 summary=dict(independent_foreign_fixture_sha256=meta['fixture_sha256'],source_rates=[48000,96000],native_pcm_words_exact=sum(s['frames']*2 for s in meta['sources']),native_source_oracle_max_error=worst,mix_frames=meta['end'],mix_oracle_max_error=error,odd_native_start=301,reembedded_odd_native_start=129,raw_fir_handles=129,exact_reexport_reingest_mix=True,original_paths_offline=True,regular_original_refusals=regular_refusals,refusals=5+regular_refusals,returned_aaf_sha256=SHA(out.read_bytes()),package_manifest_sha256=r['manifest_sha256'])
 print(json.dumps(summary));return summary,mix

if __name__=='__main__':
 exe=Path(os.environ.get('KIMO_BIN',ROOT/'target/release/kimo-mcp')).resolve()
 with tempfile.TemporaryDirectory(prefix='kimo-native-phase-aaf-') as td,Kimo(str(exe),timeout=120) as k:proof(k,Path(td))

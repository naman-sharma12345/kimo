"""Author independent mixed-native-rate embedded AAF with MIT pyaaf2 1.7.1.
The binary fixture is generated from the independent technical PCM signals in
native_pcm_clock_stdio.py, never from a Kimo export. Test-only dependency.
"""
import json,sys,tempfile,wave
from pathlib import Path
from native_pcm_clock_stdio import source96,source48,SHA

SPECS=[dict(name='Foreign 96k odd phase.PHYS',rate=96000,bits=24,frames=32769,first=301,record=41,length=4801,gain=.5),
       dict(name='Foreign 48k reference.PHYS',rate=48000,bits=16,frames=10000,first=203,record=3999,length=3200,gain=.25)]
END=9600

def author(path,meta):
 import aaf2
 from aaf2.auid import AUID
 from aaf2.rational import AAFRational
 from importlib.metadata import version
 rows=[]
 with tempfile.TemporaryDirectory(prefix='native-phase-fixture-') as td,aaf2.open(str(path),'w') as f:
  d=Path(td);a=d/'native96.wav';b=d/'native48.wav';source96(a);source48(b)
  op=f.create.OperationDef(AUID('9d2ea894-0968-11d3-8a38-0050040ef7d2'),'Mono Audio Gain','Standard gain');op.media_kind='sound';op.number_inputs=1;op['IsTimeWarp'].value=False;f.dictionary.register_def(op)
  pd=f.create.ParameterDef(AUID('e4962321-2267-11d3-8a4c-0050040ef7d2'),'Amplitude','Linear gain','Rational');f.dictionary.register_def(pd);op.parameters.append(pd)
  comp=f.create.CompositionMob('Independent 48/96 kHz sound return');comp.usage='Usage_TopLevel';f.content.mobs.append(comp)
  tc=comp.create_timeline_slot('25/1');tc.name='Record timecode';tc.segment=f.create.Timecode(25,drop=False,length=5);tc.segment.start=90000
  for i,(s,p) in enumerate(zip(SPECS,(a,b)),1):
   with wave.open(str(p),'rb') as w:raw=w.readframes(w.getnframes());assert w.getframerate()==s['rate'] and w.getnframes()==s['frames']
   filemob=f.create.SourceMob(s['name']);f.content.mobs.append(filemob);ess,fs=filemob.create_essence(s['rate'],'sound');fs.segment.length=s['frames']
   dsc=f.create.PCMDescriptor();filemob.descriptor=dsc;block=2*(s['bits']//8)
   for key,val in [('Channels',2),('BlockAlign',block),('SampleRate',s['rate']),('AverageBPS',s['rate']*block),('QuantizationBits',s['bits']),('AudioSamplingRate',s['rate']),('Length',s['frames'])]:dsc[key].value=val
   dsc['ContainerFormat'].value=f.dictionary.lookup_containerdef('AAF');dsc['Locked'].value=True;ess.open('w').write(raw)
   master=f.create.MasterMob('Master '+s['name']);f.content.mobs.append(master);ms=master.create_timeline_slot(s['rate']);ms.segment=filemob.create_source_clip(fs.slot_id,0,s['frames'])
   slot=comp.create_sound_slot(48000);slot.name='Foreign lane '+str(i);slot['PhysicalTrackNumber'].value=i;seq=slot.segment
   seq.components.append(f.create.Filler('sound',s['record']))
   sc=master.create_source_clip(ms.slot_id,s['first'],s['length'])
   group=f.create.OperationGroup(op,length=s['length'],media_kind='sound');group.segments.append(sc);group.parameters.append(f.create.ConstantValue(pd,AAFRational(str(s['gain']))))
   seq.components.append(group);seq.components.append(f.create.Filler('sound',END-s['record']-s['length']));seq.length=END
   rows.append(dict(**s,physical_track=i,pcm_sha256=SHA(raw),pcm_bytes=len(raw),file_mob_id=bytes(filemob.mob_id.bytes_le).hex(),master_mob_id=bytes(master.mob_id.bytes_le).hex()))
 meta.write_text(json.dumps(dict(author='pyaaf2 '+version('pyaaf2'),fixture_sha256=SHA(path.read_bytes()),end=END,sources=rows),indent=2)+'\n')

if __name__=='__main__':author(Path(sys.argv[1]),Path(sys.argv[2]))

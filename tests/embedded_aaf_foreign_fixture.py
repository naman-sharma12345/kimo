"""Build a genuinely foreign AAF via unmodified MIT pyaaf2 1.7.1.
All sound is deterministic independently authored technical PCM words, not
music or recordings. This helper is only needed to regenerate the checked-in
binary fixture; Kimo and ordinary gates require no pyaaf2 runtime dependency.
"""
import hashlib,json,sys,tempfile,wave,shutil
from pathlib import Path

RATE=48000
END=19200
SOURCES=[dict(name="../escape-radio",ch=2,bits=16,n=12001,salt=3),dict(name="boom",ch=1,bits=24,n=16001,salt=7),dict(name="room",ch=2,bits=32,n=10003,salt=11)]
LANES=[dict(name="Production radio",physical=1,edits=[dict(source=0,at=17,length=4801,start=401,gain={"constant":0.5}),dict(source=0,at=5325,length=3001,start=3011,gain={"linear":True,"sample_gain_points":[[0,.25],[1001,.75],[3001,.5]]})]),dict(name="Production boom",physical=2,edits=[dict(source=1,at=101,length=6001,start=713,gain={"linear":False,"sample_gain_points":[[0,.5],[3001,.25],[6001,.25]]})]),dict(name="Room tone",physical=3,edits=[dict(source=2,at=7001,length=4097,start=1234,gain=None)])]

def words(s):
    # Deliberately asymmetric and non-periodic across the two channels;
    # generously attenuated to avoid any final-mix limiter engagement.
    raw=bytearray();mod=1<<(s['bits']-5);step=s['bits']//8
    for i in range(s['n']):
        for ch in range(s['ch']):
            n=((i*(19037+ch*313)+s['salt']*3137+ch*5191) % mod)-mod//2
            if i in (401,713,1234,3011):n=mod//2-1 if ch%2==0 else -mod//2
            raw.extend(n.to_bytes(step,'little',signed=True))
    return bytes(raw)

def sha(b):return hashlib.sha256(b).hexdigest()

def author(path,meta):
    import aaf2
    from aaf2.rational import AAFRational
    from aaf2.auid import AUID
    from importlib.metadata import version
    with tempfile.TemporaryDirectory(prefix='foreign-aaf-data-') as td:
        paths=[]
        for i,s in enumerate(SOURCES):
            p=Path(td)/f'signal-{i}.wav';paths.append(p)
            with wave.open(str(p),'wb') as w:w.setnchannels(s['ch']);w.setsampwidth(s['bits']//8);w.setframerate(RATE);w.writeframes(words(s))
        with aaf2.open(str(path),'w') as f:
            op=f.create.OperationDef(AUID('9d2ea894-0968-11d3-8a38-0050040ef7d2'),'Mono Audio Gain','Standard AMWA gain');op.media_kind='sound';op.number_inputs=1;op['IsTimeWarp'].value=False;f.dictionary.register_def(op)
            pd=f.create.ParameterDef(AUID('e4962321-2267-11d3-8a4c-0050040ef7d2'),'Amplitude','Linear gain','Rational');f.dictionary.register_def(pd);op.parameters.append(pd)
            linear=f.create.InterpolationDef(AUID('5b6c85a4-0ede-11d3-80a9-006008143e6f'),'Linear','Linear gain');f.dictionary.register_def(linear)
            hold=f.create.InterpolationDef(AUID('5b6c85a5-0ede-11d3-80a9-006008143e6f'),'Constant','Hold gain');f.dictionary.register_def(hold)
            masters=[];source_rows=[]
            for i,s in enumerate(SOURCES):
                # Direct pyaaf2 native object API avoids its WAV helper's
                # sample-width limit at 32-bit; no audio transcoder involved.
                filemob=f.create.SourceMob(s['name']+'.PHYS');f.content.mobs.append(filemob)
                ess,fs=filemob.create_essence(RATE,'sound');fs.segment.length=s['n']
                descriptor=f.create.PCMDescriptor();filemob.descriptor=descriptor
                block=s['ch']*(s['bits']//8)
                for key,v in [('Channels',s['ch']),('BlockAlign',block),('SampleRate',RATE),('AverageBPS',RATE*block),('QuantizationBits',s['bits']),('AudioSamplingRate',RATE),('Length',s['n'])]:descriptor[key].value=v
                descriptor['ContainerFormat'].value=f.dictionary.lookup_containerdef('AAF');descriptor['Locked'].value=True
                ess.open('w').write(words(s))
                m=f.create.MasterMob(s['name']);f.content.mobs.append(m);slot=m.create_timeline_slot(RATE);slot.segment=filemob.create_source_clip(fs.slot_id,0,s['n'])
                masters.append((m,slot));source_rows.append(dict(**s,aaf_name=filemob.name,file_mob_id=bytes(filemob.mob_id.bytes_le).hex(),file_slot_id=slot.segment.slot_id,pcm_sha256=sha(words(s)),pcm_bytes=len(words(s)),master_mob_id=bytes(m.mob_id.bytes_le).hex(),master_slot_id=slot.slot_id))
            comp=f.create.CompositionMob('FOREIGN 48k independent production sound');comp.usage='Usage_TopLevel';f.content.mobs.append(comp)
            tc=comp.create_timeline_slot('25/1');tc.name='Record timecode';tc.segment=f.create.Timecode(25,drop=False,length=10);tc.segment.start=90000
            result=[]
            for lane in LANES:
                slot=comp.create_sound_slot(RATE);slot.name=lane['name'];slot['PhysicalTrackNumber'].value=lane['physical'];seq=slot.segment;cursor=0;actual=[]
                for edit in lane['edits']:
                    if cursor<edit['at']:seq.components.append(f.create.Filler('sound',edit['at']-cursor))
                    m,ms=masters[edit['source']];sc=m.create_source_clip(ms.slot_id,edit['start'],edit['length']);g=edit['gain'];seg=sc
                    if g is not None:
                        seg=f.create.OperationGroup(op,length=edit['length'],media_kind='sound');seg.segments.append(sc)
                        if 'constant' in g:par=f.create.ConstantValue(pd,AAFRational(str(g['constant'])))
                        else:
                            par=f.create.VaryingValue(pd,linear if g['linear'] else hold)
                            for t,v in g['sample_gain_points']:par.add_keyframe(AAFRational(t,edit['length']),AAFRational(str(v)))
                        seg.parameters.append(par)
                    actual.append(dict(**edit,item_index=len(seq.components)));seq.components.append(seg);cursor=edit['at']+edit['length']
                if cursor<END:seq.components.append(f.create.Filler('sound',END-cursor))
                seq.length=END;result.append(dict(name=lane['name'],physical=lane['physical'],slot_id=slot.slot_id,edits=actual))
            composition_id=bytes(comp.mob_id.bytes_le).hex()
    meta.write_text(json.dumps(dict(author='pyaaf2 '+version('pyaaf2'),fixture_sha256=sha(path.read_bytes()),composition_mob_id=composition_id,name='FOREIGN 48k independent production sound',rate=48000,picture_rate=[25,1],timecode_start_frames=90000,sequence_end=END,sources=source_rows,lanes=result),indent=2)+'\n')

def author_pan(source,path):
    """Unmodified SDK authors a genuine Pan op/parameter on the mono lane.
    A standard Pan UUID must not be mistaken for the old mislabeled gain."""
    import aaf2
    from aaf2.auid import AUID
    from aaf2.rational import AAFRational
    from aaf2.components import OperationGroup
    shutil.copyfile(source,path)
    with aaf2.open(str(path),'rw') as f:
        op=f.create.OperationDef(AUID('9d2ea893-0968-11d3-8a38-0050040ef7d2'),'Mono Audio Pan','AMWA Pan');op.media_kind='sound';op.number_inputs=1;op['IsTimeWarp'].value=False;f.dictionary.register_def(op)
        pd=f.create.ParameterDef(AUID('e4962322-2267-11d3-8a4c-0050040ef7d2'),'Pan','Stereo pan','Rational');f.dictionary.register_def(pd);op.parameters.append(pd)
        comp,=list(f.content.compositionmobs());slot=next(s for s in comp.slots if s.name=='Production boom');group=next(x for x in slot.segment.components if isinstance(x,OperationGroup));group.operation=op;group.parameters.value=[f.create.ConstantValue(pd,AAFRational('1/4'))]

if __name__=='__main__':
    if len(sys.argv) not in (3,4):raise SystemExit('usage: python tests/embedded_aaf_foreign_fixture.py output.aaf output.json [real-pan.aaf]')
    author(Path(sys.argv[1]),Path(sys.argv[2]))
    if len(sys.argv)==4:author_pan(Path(sys.argv[1]),Path(sys.argv[3]))

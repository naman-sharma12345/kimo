"""Exact embedded native PCM AAF sound handoff, independent byte-level oracle.

This test reads the emitted Compound File Binary sector chains, AAF stored
property indices, complete native EssenceData, and the actual two-hop
CompositionMob -> MasterMob -> SourceMob references. It does not call Kimo's
AAF parser, craft-aaf, FFmpeg's AAF demuxer, or require an external Python SDK.
Only newly authored nonmusical technical sample words are used.
"""
import hashlib
import json
import os
import struct
import tempfile
from pathlib import Path
from surround_master_stdio import Kimo, refused, ROOT

U32 = lambda b, offset=0: struct.unpack_from("<I", b, offset)[0]
I64 = lambda b: struct.unpack("<q", b)[0]
U16 = lambda b, offset=0: struct.unpack_from("<H", b, offset)[0]
sha = lambda b: hashlib.sha256(b).hexdigest()
RAT = lambda b: struct.unpack("<ii", b)
UTF = lambda b: b.decode("utf-16le").rstrip("\x00")
FREE = 0xFFFFFFFF
END = 0xFFFFFFFE


def aaf_class(n):
    # SMPTE AAF object class UL in GUID field byte order.
    return bytes.fromhex("0101010d0101") + bytes([0, n]) + bytes.fromhex("060e2b3402060101")


class Compound:
    """Small fixture-only reader for MS-CFB V3/V4, both ordinary and mini streams.
    Bounds are intentionally specialized to this independently authored fixture.
    """
    def __init__(self, path):
        self.b = path.read_bytes()
        assert self.b[:8] == bytes.fromhex("d0cf11e0a1b11ae1")
        assert U16(self.b, 28) == 0xFFFE
        self.ss = 1 << U16(self.b, 30)
        assert self.ss in (512,4096) and len(self.b) % self.ss == 0
        self.ms = 1 << U16(self.b,32)
        assert self.ms == 64
        self.cutoff=U32(self.b,56)
        assert self.cutoff==4096
        # These short fixtures need only the 109 header DIFAT entries.
        fat_count=U32(self.b,44)
        assert fat_count<=109 and U32(self.b,72)==0
        fat_ids=[U32(self.b,76+4*j) for j in range(fat_count)]
        fat=b"".join(self.sector(i) for i in fat_ids)
        self.fat=struct.unpack("<"+"I"*(len(fat)//4),fat)
        directory=self.read_chain(U32(self.b,48),self.fat,self.sector)
        self.entries=[]
        for i in range(0,len(directory),128):
            e=directory[i:i+128]
            if e[66] in (1,2,5):
                n=U16(e,64)
                assert 2<=n<=64 and n%2==0
                self.entries.append(dict(name=UTF(e[:n]),kind=e[66],left=U32(e,68),
                    right=U32(e,72),child=U32(e,76),cls=e[80:96],start=U32(e,116),
                    size=struct.unpack_from("<Q",e,120)[0]))
            else:
                self.entries.append(None)
        root=self.entries[0]
        assert root["kind"]==5
        self.mini=self.read_chain(root["start"],self.fat,self.sector)[:root["size"]]
        mf=self.read_chain(U32(self.b,60),self.fat,self.sector)
        assert len(mf)==U32(self.b,64)*self.ss
        self.minifat=struct.unpack("<"+"I"*(len(mf)//4),mf)
        self.pc={}

    def sector(self,i):
        assert 0<=i<len(self.b)//self.ss-1
        return self.b[(i+1)*self.ss:(i+2)*self.ss]

    def minsector(self,i):
        b=self.mini[i*self.ms:(i+1)*self.ms]
        assert len(b)==self.ms
        return b

    @staticmethod
    def read_chain(i,table,data):
        seen=set(); pieces=[]
        while i!=END:
            assert 0<=i<len(table) and i not in seen
            seen.add(i);pieces.append(data(i));i=table[i]
        return b"".join(pieces)

    def children(self,n):
        result={};seen=set()
        def walk(i):
            if i==FREE: return
            assert i not in seen and self.entries[i] is not None
            seen.add(i);e=self.entries[i]
            walk(e["left"])
            assert e["name"] not in result
            result[e["name"]]=i
            walk(e["right"])
        walk(self.entries[n]["child"])
        return result

    def stream(self,n):
        e=self.entries[n]
        assert e["kind"]==2
        size=e["size"]
        if size==0: return b""
        table,reader,sector_size=(self.minifat,self.minsector,self.ms) if size<self.cutoff else (self.fat,self.sector,self.ss)
        b=self.read_chain(e["start"],table,reader)
        assert size<=len(b)<size+sector_size
        return b[:size]

    def props(self,n):
        if n not in self.pc:
            b=self.stream(self.children(n)["properties"])
            assert b[:2]==b"L\x20"
            count=U16(b,2);off=4+6*count
            prop={}
            for i in range(count):
                pid,form,size=struct.unpack_from("<HHH",b,4+6*i)
                assert pid not in prop and off+size<=len(b)
                prop[pid]=(form,b[off:off+size]);off+=size
            assert off==len(b)
            self.pc[n]=prop
        return self.pc[n]

    def cls(self,n): return self.entries[n]["cls"]
    def data(self,n,p):
        form,b=self.props(n)[p];assert form==0x82;return b
    def child(self,n,p):
        form,b=self.props(n)[p];assert form==0x22
        return self.children(n)[UTF(b)]
    def vector(self,n,p):
        form,b=self.props(n)[p];assert form in (0x32,0x3A)
        name=UTF(b);children=self.children(n)
        idx=self.stream(children[name+" index"])
        count=U32(idx);offset=12 if form==0x32 else 15
        stride=4 if form==0x32 else 8+idx[14]
        assert len(idx)==offset+count*stride
        keys=[U32(idx,offset+i*stride) for i in range(count)]
        assert len(set(keys))==len(keys)
        return [children[f"{name}{{{key:x}}}"] for key in keys]
    def essence(self,n):
        form,b=self.props(n)[0x2702];assert form==0x42 and b[:1]==b"U"
        return self.stream(self.children(n)[UTF(b[1:])])


def inspect(path):
    f=Compound(path)
    content=f.child(f.child(0,0x0002),0x3B03)
    mobs=f.vector(content,0x1901)
    by_id={f.data(m,0x4401):m for m in mobs}
    assert len(by_id)==len(mobs)
    essence={}
    if 0x1902 in f.props(content):
        for e in f.vector(content,0x1902):
            assert f.cls(e)==aaf_class(0x23)
            ident=f.data(e,0x2701)
            assert ident not in essence
            essence[ident]=f.essence(e)
    desc={}
    for mid,m in by_id.items():
        if f.cls(m)!=aaf_class(0x37): continue
        d=f.child(m,0x4701)
        assert f.cls(d)==aaf_class(0x48)
        rate,den=RAT(f.data(d,0x3D03));assert den==1 and RAT(f.data(d,0x3001))==(rate,1)
        ch=U32(f.data(d,0x3D07));bits=U32(f.data(d,0x3D01));count=I64(f.data(d,0x3002));align=ch*(bits//8)
        assert U16(f.data(d,0x3D0A))==align and U32(f.data(d,0x3D09))==align*rate
        slots=f.vector(m,0x4403);assert len(slots)==1
        slot=slots[0];seg=f.child(slot,0x4803)
        assert RAT(f.data(slot,0x4B01))==(rate,1) and f.cls(seg)==aaf_class(0x11)
        assert I64(f.data(seg,0x0202))==count and I64(f.data(seg,0x1201))==0
        assert f.data(seg,0x1101)==bytes(32)
        locator=None
        if 0x2F01 in f.props(d):
            locs=f.vector(d,0x2F01);assert len(locs)==1
            locator=UTF(f.data(locs[0],0x4001))
        pcm=essence.get(mid)
        if pcm is not None: assert len(pcm)==count*align and locator is None
        desc[mid]=dict(name=UTF(f.data(m,0x4402)),rate=rate,ch=ch,bits=bits,count=count,pcm=pcm,locator=locator,slot=U32(f.data(slot,0x4801)))
    assert set(essence).issubset(desc)
    comps=[m for m in mobs if f.cls(m)==aaf_class(0x35)]
    assert len(comps)==1
    result={};lane_lengths={}
    for slot in f.vector(comps[0],0x4403):
        if f.cls(slot)!=aaf_class(0x3B):continue
        seg=f.child(slot,0x4803)
        if f.cls(seg)!=aaf_class(0x0F):continue # picture-rate timecode slot
        assert RAT(f.data(slot,0x4B01))==(48000,1) and I64(f.data(slot,0x4B02))==0
        track=U32(f.data(slot,0x4804));pos=0
        for index,item in enumerate(f.vector(seg,0x1001)):
            duration=I64(f.data(item,0x0202));kind=f.cls(item);gain=None
            if kind==aaf_class(0x09):pos+=duration;continue
            if kind==aaf_class(0x0A):
                # 9D2EA894 is standard MonoAudioGain, 893 is MonoAudioPan.
                assert f.props(item)[0x0B01][1][-16:]==bytes.fromhex("94a82e9d6809d3118a380050040ef7d2")
                param=f.vector(item,0x0B03);assert len(param)==1;p=param[0]
                if f.cls(p)==aaf_class(0x3D):gain=("constant",RAT(f.data(p,0x4D01)[-8:]))
                else:
                    assert f.cls(p)==aaf_class(0x3E)
                    gain=("varying",f.props(p)[0x4E01][1][-16:],tuple((RAT(f.data(cp,0x1A03)),RAT(f.data(cp,0x1A02)[-8:])) for cp in f.vector(p,0x4E02)))
                inp=f.vector(item,0x0B02);assert len(inp)==1;item=inp[0]
                assert I64(f.data(item,0x0202))==duration
            assert f.cls(item)==aaf_class(0x11)
            master=by_id[f.data(item,0x1101)];assert f.cls(master)==aaf_class(0x36)
            mst_slot_id=U32(f.data(item,0x1102))
            mst_slots=[s for s in f.vector(master,0x4403) if U32(f.data(s,0x4801))==mst_slot_id]
            assert len(mst_slots)==1;ms=mst_slots[0];ms_clip=f.child(ms,0x4803)
            assert f.cls(ms_clip)==aaf_class(0x11) and I64(f.data(ms_clip,0x1201))==0
            file_id=f.data(ms_clip,0x1101);d=desc[file_id]
            assert U32(f.data(ms_clip,0x1102))==d["slot"] and I64(f.data(ms_clip,0x0202))==d["count"]
            assert RAT(f.data(ms,0x4B01))==(d["rate"],1)
            assert duration*d["rate"]%48000==0
            result[track,index]=dict(record=pos,length=duration,native_start=I64(f.data(item,0x1201)),gain=gain,source=d["name"])
            pos+=duration
        assert pos==I64(f.data(seg,0x0202));lane_lengths[track]=pos
    return {d["name"]:d for d in desc.values()},result,lane_lengths


def verify_pyaaf2(path, report, expected, evidence_dir):
    """Optional required-on-request independent MIT pyaaf2 parser. No SDK
    dependency in Kimo or default tests, no monkey-patching the parser/file."""
    import aaf2
    from aaf2.components import Sequence,SourceClip,OperationGroup,Filler
    from aaf2.misc import ConstantValue,VaryingValue
    from aaf2.essence import PCMDescriptor
    from importlib.metadata import version
    rat=lambda v:(v.numerator,v.denominator)
    found={};edits=[]
    with aaf2.open(str(path),"r") as f:
        for e in f.content.essencedata:
            m=e.mob;d=m.descriptor;raw=e.open().read()
            assert isinstance(d,PCMDescriptor) and m.name not in found
            r=next(r for r in report["embedded_sources"] if r["name"]==m.name)
            assert int(d["AudioSamplingRate"].value)==r["sample_rate"]==int(d["SampleRate"].value)
            assert (d["Channels"].value,d["QuantizationBits"].value,d.length)==(r["channels"],r["bits"],r["sample_frames"])
            assert len(raw)==r["pcm_bytes"] and sha(raw)==r["pcm_sha256"] and not d.locator
            assert d["BlockAlign"].value==r["channels"]*(r["bits"]//8)
            assert d["AverageBPS"].value==r["sample_rate"]*d["BlockAlign"].value
            found[m.name]=dict(name=m.name,rate=r["sample_rate"],channels=r["channels"],bits=r["bits"],frames=d.length,bytes=len(raw),sha256=sha(raw))
        assert len(found)==len(report["embedded_sources"])
        comp,=list(f.content.compositionmobs())
        for slot in comp.slots:
            if not isinstance(slot.segment,Sequence):continue
            assert int(slot.edit_rate)==48000
            cursor=0;track=slot["PhysicalTrackNumber"].value
            for i,component in enumerate(slot.segment.components):
                n=component.length;gain=None
                if isinstance(component,Filler):cursor+=n;continue
                if isinstance(component,OperationGroup):
                    assert str(component.operation.auid)=="9d2ea894-0968-11d3-8a38-0050040ef7d2"
                    p,=component.parameters
                    if isinstance(p,ConstantValue):gain=("constant",rat(p.value))
                    else:
                        assert isinstance(p,VaryingValue)
                        gain=("varying",bytes(p.interpolationdef.auid.bytes_le),tuple((rat(cp["Time"].value),rat(cp["Value"].value)) for cp in p.pointlist))
                    component,=component["InputSegments"].value
                assert isinstance(component,SourceClip)
                fs=component.slot.segment;assert isinstance(fs,SourceClip)
                source=fs.mob.name;assert source in found and fs.start==0
                assert int(component.slot.edit_rate)==found[source]["rate"]
                row=next(r for r in report["edit_map"] if (r["aaf_track_number"],r["aaf_item_index"])==(track,i))
                assert (cursor,n,component.start,source)==(row["record_start_sample"],row["record_out_exclusive_sample"]-cursor,row["embedded_source_in_native_sample"],row["embedded_source_name"])
                assert gain==expected[track,i]["gain"]
                edits.append(dict(track=track,item=i,record=cursor,length=n,source=source,native_start=component.start,gain_verified=gain is not None));cursor+=n
            assert cursor==report["sequence_out_exclusive_sample"]
        assert len(edits)==report["clips"]
    evidence=dict(implementation="pyaaf2 "+version("pyaaf2"),source_paths_offline=True,sources=list(found.values()),edits=edits)
    (evidence_dir/"pyaaf2-independent.json").write_text(json.dumps(evidence,indent=2))
    print(json.dumps(dict(pyaaf2=evidence["implementation"],exact_source_descriptors=len(found),exact_edits=len(edits),exact_gain_curves=sum(x["gain_verified"] for x in edits),original_paths_offline=True)))


def check_timecode(path,num,den):
    f=Compound(path);content=f.child(f.child(0,0x0002),0x3B03)
    comp,=[m for m in f.vector(content,0x1901) if f.cls(m)==aaf_class(0x35)]
    tc,=[s for s in f.vector(comp,0x4403) if f.cls(f.child(s,0x4803))==aaf_class(0x14)]
    seg=f.child(tc,0x4803)
    assert RAT(f.data(tc,0x4B01))==(num,den)
    assert I64(f.data(seg,0x1501))==0 and f.data(seg,0x1503)==b"\0"


def chunk(ident,body):return ident+struct.pack("<I",len(body))+body+bytes(len(body)%2)


def wave(path,rate,ch,bits,frames,*,salt,extra=b""):
    step=bits//8;mod=1<<bits;raw=bytearray()
    for i in range(frames):
        for j in range(ch):
            v=((i*(19037+319*j)+salt*8137+j*617) % mod)-(mod//2)
            if i==3000+j:v=mod//2-1
            raw.extend(v.to_bytes(step,"little",signed=True))
    fmt=struct.pack("<HHIIHH",1,ch,rate,rate*ch*step,ch*step,bits)
    # Recorder metadata intentionally omitted from the AAF claim, but exact
    # complete source identity includes every byte. Odd metadata and sample
    # payloads exercise RIFF padding in the authoritative stream.
    bext=bytearray(602);struct.pack_into("<QH",bext,338,4294967290,2)
    body=b"WAVE"+chunk(b"bext",bext)+chunk(b"fmt ",fmt)+chunk(b"JUNK",b"odD")+chunk(b"data",raw)+chunk(b"LIST",b"INFO")+extra
    path.write_bytes(b"RIFF"+struct.pack("<I",len(body))+body)
    return bytes(raw)


def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    rate=48000;t=lambda n:n/rate;h=401
    files={};originals={}
    for name,clock,ch,bits,frames,salt in [("radio L R",48000,2,16,49649,7),("boom",96000,1,24,99201,13),("room",48000,1,32,49649,23)]:
        path=d/(name+".wav");raw=wave(path,clock,ch,bits,frames,salt=salt)
        aid=c("import_media",path=str(path))["asset_id"]
        files[aid]=(path,raw,clock,ch,bits);originals[aid]=path.read_bytes()
    a,b,dial=list(files)
    tr=c("add_track",name="Dialogue")['track_id']
    other=c("add_track",name="Ambience")['track_id']
    pic=c("add_track",name="Locked picture")['track_id']
    c("add_clip",track_id=pic,source_type="solid",color=[0,0,0,1],start=0,duration=1.2)
    clips={}
    def add(aid,track,record,length,source_48):
        cid=c("add_audio_clip",asset_id=aid,track_id=track,start=t(record),duration=t(length),in_point=t(source_48))["clip_id"]
        clips[cid]=[aid,record,length,source_48*files[aid][2]//rate]
        return cid
    first=add(a,tr,4801,9600,10001)
    second=add(a,tr,14401,4800,19001)
    third=add(a,tr,26000,4097,30001)
    overlap=add(a,tr,7000,3000,12000)
    boom=add(b,tr,12003,4801,4001)
    room=add(dial,other,30001,3840,19201)
    # True split edit keeps picture clip geometry but modifies the effective
    # sound cut. A second overlapping item must remain an independent lane.
    c("set_split_edit",clip_id=second,kind="j",seconds=t(37))
    clips[first][2]-=37;clips[second][1]-=37;clips[second][2]+=37;clips[second][3]-=37
    c("set_audio",clip_id=first,volume=.5)
    for tm,v in [(0,.25),(1920,.75),(4800,.5)]:c("set_audio_volume_key",clip_id=second,time=t(tm),value=v,ease="linear")
    out=d/"embedded.aaf";cmd=lambda path,**kw:c("export_aaf",path=str(path),audio_post=True,embedded_handles=h,**kw)
    refused(lambda:cmd(out),"reviewed complete original pin")
    assert not out.exists()
    c("pin_original_media",asset_ids=list(files))
    before=c("get_project")
    linked=d/"linked.aaf";c("export_aaf",path=str(linked),audio_post=True)
    report=cmd(out)
    assert report["embedded"] and report["verified_embedded_essence"] and not report["external_media_locators"]
    assert sha(out.read_bytes())==report["file_sha256"]
    assert report["clips"]==len(clips) and report["original_sources"]==3 and report["sources"]==4
    assert report["sequence_out_exclusive_sample"]==57600 and report["requested_handles_native_samples_each_side"]==h
    legacy_src,legacy_edit,legacy_lanes=inspect(linked)
    assert all(x["locator"] and x["pcm"] is None for x in legacy_src.values())
    # Make the original WAV paths unavailable before independently resolving
    # every embedded source and clip's selected PCM through actual AAF objects.
    offline=d/"offline";offline.mkdir()
    for path,*_ in files.values():path.rename(offline/path.name)
    try:
        desc,actual,lanes=inspect(out)
        if os.environ.get("KIMO_VERIFY_PYAAF2")=="1":verify_pyaaf2(out,report,actual,d)
    finally:
        for path,*_ in files.values():(offline/path.name).rename(path)
    check_timecode(out,25,1)
    assert (report["picture_rate_num"],report["picture_rate_den"])==(25,1)
    assert not report["composition_drop_frame"] and report["composition_start_timecode_frames"]==0
    assert lanes==legacy_lanes and len(lanes)>=3 and set(lanes.values())=={57600}
    assert len(actual)==len(clips) and len(desc)==4
    manifest={row["embedded_source"]:row for row in report["embedded_sources"]}
    # Independent interval union (not a Kimo response replay).
    expected={a:[(9600,24202),(29600,34499)],b:[(7601,18005)],dial:[(18800,23442)]}
    # First and second share one union, while the third source range is disjoint.
    expected[a][1]=(30001-h,30001+4097+h)
    for aid,ranges in expected.items():
        found=sorted((r["original_start_native_sample"],r["original_out_exclusive_native_sample"]) for r in manifest.values() if r["original_asset_ids"]==[aid])
        assert found==ranges,(aid,found,ranges)
    pcm_total=0;words=0
    for row in manifest.values():
        aid,=row["original_asset_ids"];path,raw,clock,ch,bits=files[aid]
        assert row["original_file_sha256"]==sha(originals[aid]);block=ch*(bits//8)
        start,end=row["original_start_native_sample"],row["original_out_exclusive_native_sample"]
        want=raw[start*block:end*block];dsc=desc[row["name"]]
        assert (dsc["rate"],dsc["ch"],dsc["bits"],dsc["count"])==(clock,ch,bits,end-start)
        assert dsc["pcm"]==want and row["pcm_sha256"]==sha(want) and row["pcm_bytes"]==len(want)
        assert dsc["locator"] is None;pcm_total+=len(want);words+=(end-start)*ch
    assert pcm_total==report["embedded_pcm_bytes"]
    for row in report["edit_map"]:
        aid,record,length,start=clips[row["clip_id"]];path,raw,clock,ch,bits=files[aid]
        native_length=length*clock//rate;block=ch*(bits//8)
        assert row["source_asset_id"]==aid and row["record_start_sample"]==record and row["record_out_exclusive_sample"]==record+length
        assert (row["source_in_sample"],row["source_out_exclusive_sample"])==(start,start+native_length)
        key=row["aaf_track_number"],row["aaf_item_index"]
        real=actual[key];prior=legacy_edit[key]
        assert (real["record"],real["length"])==(record,length)==(prior["record"],prior["length"])
        assert real["gain"]==prior["gain"] and prior["native_start"]==start
        dsc=desc[real["source"]];m=manifest[row["embedded_source"]]
        assert m["name"]==real["source"] and m["original_asset_ids"]==[aid]
        offset=start-m["original_start_native_sample"]
        assert real["native_start"]==offset==row["embedded_source_in_native_sample"]
        assert row["embedded_source_out_exclusive_native_sample"]==offset+native_length
        assert offset>=h and dsc["count"]-(offset+native_length)>=h
        assert dsc["pcm"][(offset-h)*block:(offset+native_length+h)*block]==raw[(start-h)*block:(start+native_length+h)*block]
    assert sum(x["gain"] is not None for x in actual.values())==2
    assert c("get_project")==before
    prior=out.read_bytes();bad=d/"must-not-exist.aaf"
    refused(lambda:cmd(out),"exists")
    refused(lambda:cmd(bad,overwrite=True),"create-only")
    refused(lambda:c("export_aaf",path=str(bad),audio_post=True,embedded_handles=20000),"insufficient")
    refused(lambda:c("export_aaf",path=str(bad),embedded_handles=h),"requires audio_post")
    p=files[a][0];st=p.stat();decoy=bytearray(originals[a]);decoy[decoy.index(b"data")+8+123]^=8
    p.write_bytes(decoy);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:refused(lambda:cmd(bad),"SHA256")
    finally:p.write_bytes(originals[a]);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
    assert not bad.exists() and out.read_bytes()==prior and c("get_project")==before
    assert all(Path(path).read_bytes()==originals[aid] for aid,(path,*_) in files.items())
    # A rounded shorthand must never silently become an NTSC timecode
    # clock, while the actual exact rational remains accepted.
    c("new_project",width=64,height=64,fps=29.97)
    sid=c("import_media",path=str(files[a][0]))["asset_id"]
    c("add_audio_clip",asset_id=sid,start=t(17),duration=t(9601),in_point=t(3001))
    c("pin_original_media",asset_ids=[sid]);rounded=c("get_project")
    refused(lambda:cmd(bad),"rounded timecode label")
    assert not bad.exists() and c("get_project")==rounded
    c("project_set",fps=30000/1001)
    ntsc=d/"exact-ntsc.aaf";nr=cmd(ntsc)
    check_timecode(ntsc,30000,1001)
    assert (nr["picture_rate_num"],nr["picture_rate_den"])==(30000,1001)
    ns,ne,nl=inspect(ntsc);assert len(ns)==len(ne)==len(nl)==1
    e,=ne.values();assert (e["record"],e["length"],e["native_start"])==(17,9601,h)
    assert next(iter(ns.values()))["pcm"]==files[a][1][(3001-h)*4:(3001+9601+h)*4]
    # Force the selected essence cap independently of source duration.
    c("new_project",width=64,height=64,fps=25)
    huge=d/"oversized.wav";big=bytes((16<<20)+32)
    fmt=struct.pack("<HHIIHH",1,2,96000,768000,8,32)
    body=b"WAVE"+chunk(b"fmt ",fmt)+chunk(b"data",big)
    huge.write_bytes(b"RIFF"+struct.pack("<I",len(body))+body)
    aid=c("import_media",path=str(huge))["asset_id"]
    c("add_audio_clip",asset_id=aid,start=0,duration=(len(big)//8)/96000)
    c("pin_original_media",asset_ids=[aid]);largeproj=c("get_project")
    refused(lambda:c("export_aaf",path=str(bad),audio_post=True,embedded_handles=0),"exceeds 16 MiB")
    assert c("get_project")==largeproj and not bad.exists() and out.read_bytes()==prior
    print(json.dumps({"verified_embedded_pcm_bytes":pcm_total,"verified_pcm_words":words,"embedded_sources":len(desc),
        "original_sources":3,"exact_edits":len(actual),"gain_curves":2,"track_lanes":len(lanes),"max_file_bytes":len(prior),
        "source_paths_offline_during_independent_parse":True,"all_original_source_and_project_bytes_preserved":True,"refusals":8,"exact_ntsc_clock_verified":True,
        "aaf_sha256":sha(prior)}))
    return report


if __name__=="__main__":
    binary=Path(os.environ.get("KIMO_BIN",str(ROOT/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-embedded-aaf-") as temp:
        with Kimo(str(binary)) as k:proof(k,Path(temp))

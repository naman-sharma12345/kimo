"""Independent standard external foreign AAF native picture + linked PCM proof.
Actual CC0 stock 10bit AVC derivatives, real pyaaf2-authored AAF, technical PCM only.
"""
import argparse,base64,hashlib,json,os,shutil,subprocess,wave
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw
import aaf2
from aaf2 import video
from managed_native_vfr_highbit import oracle_native,native,P422
from managed_native_vfr_stock import expected,REC709
from managed_native_aperture import MT_SHA,STOCK_SHA
from verified_op1a_master_stock import wav
from verified_vfr_stock import Kimo,KimoError,file_sha
W,H=320,180
N,APF=12,1920
START=5
TC=185001
ROWS=[(0,1,None,None),(1,3,(0,2),(0,2*APF+17)),(4,1,None,None),(5,4,(1,5),(1,4*APF+93)),(9,2,(0,10),(0,8*APF+7)),(11,2,None,None)]
COUNT=13
PIC_ROLE="bt709_native_high422_10bit"
PCM_ROLE="stereo_FL_FR"
def sha(b):return hashlib.sha256(b).hexdigest()
def pos(x):return x[0]*N+x[1]
def author_video(source,target):
    assert file_sha(source) in (MT_SHA,STOCK_SHA)
    subprocess.run(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(source),"-an","-vf",
        f"fps=25,scale={W}:{H}:flags=lanczos:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,setsar=1",
        "-filter_threads","1","-frames:v",str(N),"-c:v","libx264","-profile:v","high422","-crf","12","-g","12","-bf","0",
        "-pix_fmt",P422,"-threads:v","1","-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709",
        "-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-chroma_sample_location","left",
        "-enc_time_base","1:1000","-video_track_timescale","1000","-fps_mode","passthrough","-f","mp4","-n",str(target)],check=True)
    probe=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-show_frames","-of","json",str(target)]))
    assert len(probe["streams"])==1 and len(probe["frames"])==N
    s=probe["streams"][0];assert s["codec_name"]=="h264" and s["profile"]=="High 4:2:2" and s["time_base"]=="1/1000"
    for r in [s,*probe["frames"]]:
        assert (r["width"],r["height"],r["pix_fmt"],r["sample_aspect_ratio"],r["color_range"],r["color_space"],r["color_primaries"],r["color_transfer"],r["chroma_location"])==(W,H,P422,"1:1","tv","bt709","bt709","bt709","left")
    assert [int(r["pts"]) for r in probe["frames"]]==[40*i for i in range(N)]
    b=native(target,P422);assert len(b)==N*W*H*4;words=np.frombuffer(b,"<u2")
    assert set((words%4).tolist())=={0,1,2,3} and words.max()<=1023
    fsize=W*H*4
    return [b[i*fsize:(i+1)*fsize] for i in range(N)]

def author_wav(path,i):
    t=np.arange(N*APF,dtype=np.int64);q=np.stack(((t*(104729+997*i)+137)%(2**22)-2**21,(t*(17389+211*i)+7907)%(2**22)-2**21),axis=1)
    q[3*APF:4*APF,i]=0;q[11*APF:]=0
    u=q.astype(np.uint32);packed=np.stack([u&255,(u>>8)&255,(u>>16)&255],axis=-1).astype("u1")
    wav(path,packed);return q,packed

def author_aaf(path,pictures,audios):
    mappings=[]
    with aaf2.open(str(path),'w') as f:
        def file(kind,filename,n,tc,tag):
            rate=25 if kind=='picture' else 48000
            a=f.create.SourceMob('Actual foreign '+kind+tag)
            s=a.create_empty_slot(rate,kind,slot_id=5);s.name='Source '+kind;s.segment.length=n
            t=a.create_timecode_slot(25,25,False,n if kind=='picture' else n//APF);t.name='Source timecode';t.segment.start=tc
            d=f.create.CDCIDescriptor() if kind=='picture' else f.create.PCMDescriptor()
            d['SampleRate'].value=rate;d['Length'].value=n;d['ContainerFormat'].value=f.dictionary.lookup_containerdef('External')
            loc=f.create.NetworkLocator()
            # Deliberately duplicate unreachable locator labels; only MobID/slot+full hash may bind a file.
            loc['URLString'].value='file:///NONEXISTENT_WORKSTATION/'+('same.mov' if kind=='picture' else 'same.wav');d['Locator'].append(loc)
            if kind=='picture':
                for k,v in {'StoredWidth':W,'StoredHeight':H,'ComponentWidth':10,'HorizontalSubsampling':2,'VerticalSubsampling':1,
                    'FrameLayout':'FullFrame','VideoLineMap':[0,0],'ImageAspectRatio':'16/9','Compression':video.compression_ids['AVCHigh422Unconstrained'],
                    'ColorSiting':'CoSiting','BlackReferenceLevel':64,'WhiteReferenceLevel':940,'ColorRange':897,
                    'TransferCharacteristic':'TransferCharacteristic_ITU709','ColorPrimaries':'ColorPrimaries_ITU709','CodingEquations':'CodingEquations_ITU709'}.items():d[k].value=v
            else:
                for k,v in {'AudioSamplingRate':48000,'Channels':2,'QuantizationBits':24,'BlockAlign':6,'AverageBPS':288000,'Locked':True}.items():d[k].value=v
            a.descriptor=d;f.content.mobs.append(a)
            m=f.create.MasterMob('Editorial '+kind+tag);ms=m.create_timeline_slot(rate,slot_id=9);ms.name='Master '+kind
            ms.segment=a.create_source_clip(slot_id=s.slot_id,start=0,length=n,media_kind=kind);f.content.mobs.append(m)
            mappings.append({"file_mob_id":a['MobID'].data.hex(),"file_slot_id":5,"path":str(filename),"sha256":file_sha(filename),"role":PIC_ROLE if kind=="picture" else PCM_ROLE,"source_tc":tc,"label":a.name,"master_id":m["MobID"].data.hex()})
            return m,ms
        pics=[file('picture',p,N,90421+i*2000,str(i)) for i,p in enumerate(pictures)]
        snd=[file('sound',p,N*APF,123456+i*3000,str(i)) for i,p in enumerate(audios)]
        comp=f.create.CompositionMob('Independent foreign editor AAF');comp.usage='Usage_TopLevel';f.content.mobs.append(comp)
        t=comp.create_timeline_slot(25,slot_id=11);t.segment=f.create.Timecode(25,False,COUNT);t.name='Record TC';t.segment.start=TC
        for kind,media,rate,apf,track in [('picture',pics,25,1,4),('sound',snd,48000,APF,7)]:
            slot=comp.create_empty_sequence_slot(rate,media_kind=kind)
            slot.name='V4 reviewed picture' if kind=='picture' else 'A7 reviewed stereo';slot['PhysicalTrackNumber'].value=track
            for start,n,v,a in ROWS:
                e=v if kind=='picture' else a
                if e is None:slot.segment.components.append(f.create.Filler(kind,n*apf))
                else:
                    i,src=e;m,ms=media[i];slot.segment.components.append(m.create_source_clip(slot_id=ms.slot_id,start=src,length=n*apf,media_kind=kind))
            slot.segment.length=COUNT*apf
    # Independent SDK re-open and follow actual standard source references.
    with aaf2.open(str(path),'r') as f:
        comp=next(m for m in f.content.mobs if m.classdef.class_name=="CompositionMob")
        comp_id=comp['MobID'].data.hex();assert len(f.content.essencedata)==0
        assert comp.slots[0].segment.start==TC
        assert len(comp.slots)==3
        for slot,k,apf in ((comp.slots[1],2,1),(comp.slots[2],3,APF)):
            assert slot.segment.length==COUNT*apf
            for item,row in zip(slot.segment.components,ROWS,strict=True):
                assert item.length==row[1]*apf
                e=row[k]
                if e is None:assert item.classdef.class_name=="Filler"
                else:
                    m=item.mob
                    assert item.start==e[1] and item.slot.slot_id==9
                    source=item.slot.segment.mob;entry=mappings[e[0]+(0 if k==2 else 2)]
                    assert source["MobID"].data.hex()==entry["file_mob_id"] and source.slots[0].slot_id==5
    return mappings,comp_id
def params(aaf,dest,mappings):
    return dict(source_aaf=str(aaf),source_aaf_sha256=file_sha(aaf),record_start_frame=START,dest_dir=str(dest),
                sources=[{k:v for k,v in m.items() if k in ("file_mob_id","file_slot_id","path","sha256","role")} for m in mappings])
def reject(k,method,reason=None,**a):
    before=k.call("get_project")
    try:k.call(method,**a)
    except KimoError as e:
        assert reason is None or reason.lower() in str(e).lower(),(method,reason,str(e))
        assert k.call("get_project")==before
        return {"command":method,"code":e.code,"reason":str(e)}
    raise AssertionError(("unexpected success",method,a))
def image(path,want):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        h,c=f.header(),f.channels();assert set(c)==set("RGBA") and h["pixelAspectRatio"]==1. and h["whiteLuminance"]==100.
        np.testing.assert_allclose(h["chromaticities"],REC709.ravel(),rtol=0,atol=1e-6)
        got=np.stack([c[n].pixels.copy() for n in "RGBA"],axis=2)
    assert got.shape==want.shape and np.array_equal(got[...,3],want[...,3])
    err=np.abs(got.astype(np.float64)-want.astype(np.float64))
    assert np.all(err<=2*np.abs(np.spacing(want)).astype(np.float64)),(str(path),err.max(),int(np.count_nonzero(err>2*np.abs(np.spacing(want)))))
    # Exact Float32 storage bits, not merely numeric +/-zero equality.
    assert np.array_equal(got.astype('<f4').view('<u4'),want.astype('<f4').view('<u4')),(str(path),"native FLOAT32 bits differ from independent oracle")
    assert sha(got.astype('<f4').tobytes())==sha(want.astype('<f4').tobytes())
    thumb=Image.fromarray(np.uint8(np.clip(got[...,:3],0,1)**(1/2.2)*255+.5))
    return {"rgba_words":int(got.size),"max_abs_error":float(err.max()),"unequal_words":int(np.count_nonzero(got!=want)),"sha256":sha(got.tobytes()),"empty_pixels":int((got[...,3]==0).sum())},thumb
def pcm(k,target,q,start=0,stage="source"):
    r=k.call("read_samples",target=target,start=start,end=start+len(q)/48000,channels="all",stage=stage,format="base64_f32le",max_samples=len(q))
    got=np.frombuffer(base64.b64decode(r["data"]),"<f4").reshape(2,-1);want=(q.T.astype(np.float64)/8388608).astype("<f4")
    np.testing.assert_array_equal(got,want)
    return {"words":int(got.size),"sha256":sha(got.tobytes())}
def mutate(p,at,b):
    st=p.stat()
    with p.open("r+b") as f:f.seek(at);old=f.read(len(b));f.seek(at);f.write(b)
    os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns));return old
def copied(aaf,out,name,edit):
    p=out/(name+".aaf");shutil.copyfile(aaf,p)
    with aaf2.open(str(p),"rw") as f:
        c=next(m for m in f.content.mobs if m.classdef.class_name=="CompositionMob");edit(f,c)
    return p
def meta_attack(p,src):
    shutil.copyfile(src,p)
    with aaf2.open(str(p),"rw") as f:
        md=f.root["MetaDictionary"].value
        for cd in md["ClassDefinitions"]:
            try:props=cd["Properties"]
            except (KeyError,AttributeError):continue
            if props.value is None:continue
            for pd in props:
                if pd["LocalIdentification"].value==0x3301:
                    pd["Type"].value=f.metadict.lookup_typedef("aafUInt16").auid
                    return
    raise AssertionError("standard ComponentWidth metadata property absent")
def owner_attack(p,src):
    from aaf2.auid import AUID
    shutil.copyfile(src,p)
    with aaf2.open(str(p),"rw") as f:
        classes=f.root["MetaDictionary"].value["ClassDefinitions"]
        correct=next(c for c in classes if c.auid==AUID("0d010101-0101-2800-060e-2b3402060101"))
        wrong=next(c for c in classes if c.auid==AUID("0d010101-0101-4200-060e-2b3402060101"))
        prop=next(q for q in correct["Properties"] if q["LocalIdentification"].value==0x3301)
        moved=correct["Properties"].pop(prop.unique_key)
        wrong["Properties"].append(moved)
def race(a,out,project,live,clip,clipq,mix,first,start):
    if os.name!="posix":return {"skipped":"POSIX decoder-time wrapper"}
    d=out/"transient-race";d.mkdir();decoy=d/"decoy.wav";backup=d/"backup.wav";events=d/"events.jsonl";wrapper=d/"ffmpeg"
    with wave.open(str(live),"rb") as f:
        q=np.frombuffer(f.readframes(f.getnframes()),"u1").reshape(-1,2,3)
    wav(decoy,np.zeros_like(q));h=file_sha(live);bad=file_sha(decoy)
    wrapper.write_text("""#!/usr/bin/python3
import os,sys,subprocess,json,hashlib
from pathlib import Path
args=sys.argv[1:]; path=Path(os.environ['W41_RACE_LIVE']); decoy=Path(os.environ['W41_RACE_DECOY']); backup=Path(os.environ['W41_RACE_BACKUP']); real=os.environ['W41_RACE_FFMPEG']
inputs=[args[i+1] for i,x in enumerate(args[:-1]) if x=='-i']
chosen=next((p for p in inputs if Path(p).name=='source.wav' or p==str(path)),None)
if chosen is None:sys.exit(subprocess.run([real,*args]).returncode)
os.replace(path,backup);os.replace(decoy,path)
try:
 with open(os.environ['W41_RACE_EVENTS'],'a') as f:f.write(json.dumps({'input':chosen,'decoy_live_sha':hashlib.sha256(path.read_bytes()).hexdigest()})+'\\n')
 code=subprocess.run([real,*args]).returncode
finally:
 os.replace(path,decoy);os.replace(backup,path)
sys.exit(code)
""")
    wrapper.chmod(0o700)
    env=dict(PATH=str(d)+os.pathsep+os.environ["PATH"],W41_RACE_LIVE=str(live),W41_RACE_DECOY=str(decoy),W41_RACE_BACKUP=str(backup),W41_RACE_FFMPEG=shutil.which("ffmpeg"),W41_RACE_EVENTS=str(events))
    old={k:os.environ.get(k) for k in env};os.environ.update(env)
    try:
        with Kimo(str(a.engine)) as k:
            k.call("load_project",path=str(project))
            reads=[pcm(k,f"clip:{clip}",clipq,stage=x) for x in ("source","post_filter")]
            mx=pcm(k,"mix",mix,start=START/25,stage="post_mix")
            movie=out/"race-exact-native-range.mov"
            k.call("export_alpha",path=str(movie),format="prores4444",audio=True,start=start/25,end=(start+1)/25)
            result=subprocess.check_output(["/usr/bin/ffmpeg","-v","error","-i",str(movie),"-map","0:a:0","-vn","-c:a","pcm_s24le","-f","s24le","-"])
            assert result==first.tobytes() and file_sha(live)==h
    finally:
        for k,v in old.items():
            if v is None:os.environ.pop(k,None)
            else:os.environ[k]=v
    seen=[json.loads(x) for x in events.read_text().splitlines()]
    assert len(seen)>=4 and all(Path(x["input"]).name=="source.wav" and x["decoy_live_sha"]==bad for x in seen),seen
    return {"decoded_launches":len(seen),"events":seen,"source_reads":reads,"mix":mx,"movie_pcm24_words":APF*2,"movie_sha256":file_sha(movie)}
def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for k in ("engine","out","mount","speed"):ap.add_argument("--"+k,type=Path,required=True)
    ap.add_argument("--old-engine",type=Path);ap.add_argument("--require-inspector",action="store_true")
    a=ap.parse_args()
    for k,v in vars(a).items():
        if isinstance(v,Path):setattr(a,k,v.resolve())
    out=a.out;out.mkdir(parents=True,exist_ok=False);orig=out/"independent-sources";orig.mkdir()
    pics=[orig/"mthood.mp4",orig/"speedboat.mp4"];sounds=[orig/"recorder-1.wav",orig/"recorder-2.wav"]
    native_frames=[author_video(s,p) for s,p in zip((a.mount,a.speed),pics)]
    q,packs=zip(*(author_wav(p,i) for i,p in enumerate(sounds)))
    source_aaf=orig/"foreign-editor.aaf";mapping,comp=author_aaf(source_aaf,pics,sounds)
    print("Independent pyaaf2 actual foreign AAF and 24 native stock source frames authored",flush=True)
    expect_pic=[np.zeros((H,W,4),np.float32) for _ in range(COUNT)]
    expect_mix=np.zeros((COUNT*APF,2),np.int64)
    for start,n,v,s in ROWS:
        if v is None:continue
        for i in range(n):expect_pic[start+i]=expected(oracle_native(native_frames[v[0]][v[1]+i],P422,W,H),0)
        expect_mix[start*APF:(start+n)*APF]=q[s[0]][s[1]:s[1]+n*APF]
    dest=out/"native-edit";neg={};metrics=[];thumbs=[]
    with Kimo(str(a.engine)) as k:
        before=k.call("get_project");args=params(source_aaf,dest,mapping)
        if a.require_inspector:
            inspected=k.call("inspect_verified_foreign_aaf_av_edit",source_aaf=str(source_aaf),source_aaf_sha256=file_sha(source_aaf))
            assert inspected["composition"]["mob_id"]==comp and inspected["composition"]["frame_count"]==COUNT
            assert inspected["locator_resolved"] is False and inspected["source_media_probed"] is False and k.call("get_project")==before
            assert {(x["file_mob_id"],x["file_slot_id"],x["required_role"]) for x in inspected["required_source_mappings"]}=={(x["file_mob_id"],x["file_slot_id"],x["role"]) for x in mapping}
            assert [(x["record_start_frame"],x["frame_count"],x["filler"]) for x in inspected["rows"]]==[(r[0],r[1],r[2] is None) for r in ROWS]
        r=k.call("ingest_verified_foreign_aaf_av_edit",**args)
        assert k.call("get_project")==before
        print("Native AAF ingested",r,flush=True)
        assert r["project_schema"]==38 and r["linked_pairs"]==3 and r["record_out_exclusive_frame"]==START+COUNT
        assert r["manifest_sha256"]==file_sha(dest/"manifest.json")
        m=json.loads((dest/"manifest.json").read_text());p=dest/"project.kimo";assert m["composition"]["mob_id"]==comp and m["composition"]["timecode_start_frames"]==TC
        if a.old_engine is not None:
            with Kimo(str(a.old_engine)) as old:neg["old-reader-schema38"]=reject(old,"load_project","schema_version 38",path=str(p))
            (out/"old-reader-schema38.json").write_text(json.dumps({"old_engine_sha256":file_sha(a.old_engine),"project_sha256":file_sha(p),"refusal":neg["old-reader-schema38"]},indent=2))
            print("Previous accepted reader refuses schema38",flush=True)
        assert file_sha(dest/"source.aaf")==file_sha(source_aaf)
        assert len(m["sources"])==4 and len(m["rows"])==len(ROWS)
        for s in m["sources"]:
            j=next(i for i,x in enumerate(mapping) if x["file_mob_id"]==s["file_mob_id"])
            assert s["file_slot_id"]==5 and s["locator_resolved"] is False and s["sha256"]==mapping[j]["sha256"]==file_sha(dest/s["relative_path"])
            assert s["source_timecode_start_frames"]==mapping[j]["source_tc"]
            if j<2:
                b=s["actual_native"];assert b["native_layout"]==P422 and b["native_10bit_yuv_frame_sha256"]==[sha(x) for x in native_frames[j]]
                assert b["presentation_ticks"]==list(range(0,N*40,40))
            else:assert s["actual_native"]["frames"]==N*APF
        for row,expected_row in zip(m["rows"],ROWS,strict=True):
            off,n,v,s=expected_row
            assert (row["record_start_frame"],row["frame_count"],row["filler"])==(START+off,n,v is None)
            if v is not None:
                assert row["picture"]["source_start_frame"]==v[1] and row["sound"]["source_start_sample"]==s[1]
                assert row["picture"]["master_mob_id"]==mapping[v[0]]["master_id"] and row["sound"]["master_mob_id"]==mapping[s[0]+2]["master_id"]
        active=[x for x in m["rows"] if not x["filler"]];first=active[0]
        k.call("load_project",path=str(p));links=k.call("inspect_av_links");assert len(links["groups"])==3
        for x in active:
            g=next(g for g in links["groups"] if g["group_id"]==x["link"]["group_id"])
            assert all(v["start_tick"]==x["record_start_frame"]*APF and v["end_tick"]==(x["record_start_frame"]+x["frame_count"])*APF for v in g["members"])
        v=k.call("export_scene_linear_exr_sequence",dest_dir=str(out/"native-frames"),start_frame=START,frame_count=COUNT,alpha_mode="straight")
        seq=json.loads((out/"native-frames/manifest.json").read_text());assert v["manifest_sha256"]==file_sha(out/"native-frames/manifest.json")
        for i,f in enumerate(seq["frames"]):
            mm,t=image(out/"native-frames"/f["file"],expect_pic[i]);metrics.append(mm);thumbs.append(t)
        print("Native full picture exact clock/color/filler oracle",len(metrics),max(x["max_abs_error"] for x in metrics),flush=True)
        audio=[];mix=pcm(k,"mix",expect_mix,START/25,"post_mix")
        for x in active:
            j=next(i for i,mr in enumerate(mapping[2:]) if mr["file_mob_id"]==x["sound"]["file_mob_id"])
            st=x["sound"]["source_start_sample"];n=x["frame_count"]*APF
            for stage in ("source","post_filter"):audio.append(pcm(k,f"clip:{x['sound']['clip_id']}",q[j][st:st+n],stage=stage))
        gid=first["link"]["group_id"];k.call("edit_linked_av",group_id=gid,kind="trim_head",delta_frames=1)
        st=first["sound"]["source_start_sample"];trim_audio=pcm(k,f"clip:{first['sound']['clip_id']}",q[0][st+APF:st+3*APF])
        trim=out/"trim.exr";k.call("render_float_exr",time=(first["record_start_frame"]+1)/25,path=str(trim));trim_proof=image(trim,expect_pic[2])[0]
        k.call("undo");k.call("save_project",path=str(p));k.call("load_project",path=str(p));assert pcm(k,"mix",expect_mix,START/25,"post_mix")==mix
        # Original graph remains an inert source asset, pins cannot be erased.
        neg["inert-aaf"]=reject(k,"add_clip","inert",track_id=m["placement"]["picture_track_id"],asset_id=m["original_aaf_asset_id"],source_type="media",start=0,duration=1/25)
        neg["unpin"]=reject(k,"unpin_original_media","AAF",asset_ids=[m["original_aaf_asset_id"]])
        neg["spoofed-whole-export-track"]=reject(k,"export_aaf","provenance",path=str(out/"disallowed.aaf"),track_id="unrelated-track-id")
        assert not (out/"disallowed.aaf").exists()
        wrong=json.loads(p.read_text());wrong["kimo"]["schema_version"]=37;down=dest/"bad-schema.kimo";down.write_text(json.dumps(wrong));neg["schema-downgrade"]=reject(k,"load_project","schema",path=str(down))
        wrong=json.loads(p.read_text());wrong["editorial"].pop("verified_external_aaf")
        unbound=dest/"unbound-original-aaf.kimo";unbound.write_text(json.dumps(wrong))
        neg["unbound-inert-aaf-and-cfr"]=reject(k,"load_project",None,path=str(unbound))
        neg["generic-unbound-aaf-media"]=reject(k,"import_media",None,path=str(source_aaf))
        # Live same-stat original AAF mutation must block independent native picture
        # output and direct PCM/mix. Restore originals and previous EXR untouched.
        warm=out/"warm.exr";k.call("render_float_exr",time=(START+1)/25,path=str(warm));h=file_sha(warm)
        docpath=dest/"source.aaf";offset=docpath.stat().st_size-100
        with docpath.open("rb") as f:f.seek(offset);b=f.read(1)
        old=mutate(docpath,offset,bytes([b[0]^1]))
        try:
            neg["graph-same-stat-picture"]=reject(k,"render_float_exr",None,time=(START+1)/25,path=str(warm));assert file_sha(warm)==h
            neg["graph-same-stat-audio"]=reject(k,"read_samples",None,target=f"clip:{first['sound']['clip_id']}",start=0,end=1/25)
        finally:mutate(docpath,offset,old)
        # Genuine foreign graph alterations, not Kimo-private JSON rewrites.
        altered=[
            ("wrong-source-slot",lambda f,c:setattr(c.slots[1].segment.components[1],"slot_id",10)),
            ("contradictory-record-timecode",lambda f,c:setattr(c.slots[0].segment,"length",COUNT+1)),
            ("nonframe-sound-record-length",lambda f,c:setattr(c.slots[2].segment.components[1],"length",3*APF-1)),
            ("composition-other-rate",lambda f,c:setattr(c.slots[1],"edit_rate",24)),
            ("unsupported-picture-component",lambda f,c:c.slots[1].segment.components.__setitem__(1,f.create.Sequence("picture",3))),
            ("mismatched-color",lambda f,c:setattr(next(x for x in f.content.mobs if x.classdef.class_name=="SourceMob" and x.descriptor.classdef.class_name=="CDCIDescriptor").descriptor["ColorRange"],"value",898)),
        ]
        reasons={"wrong-source-slot":"kind/slot/extent","contradictory-record-timecode":"unpaired composition timecode",
            "nonframe-sound-record-length":"align exact 25fps","composition-other-rate":"record edit rate",
            "unsupported-picture-component":"exact standard SourceClip","mismatched-color":"property 3306"}
        for name,edit in altered:
            bad=copied(source_aaf,out,name,edit);neg[name]=reject(k,"ingest_verified_foreign_aaf_av_edit",reasons[name],**params(bad,out/(name+"-refused"),mapping))
        bad=(out/"truncated-cfb.aaf");bad.write_bytes(source_aaf.read_bytes()[:4096])
        neg["truncated-cfb"]=reject(k,"ingest_verified_foreign_aaf_av_edit",None,**params(bad,out/"trunc-refused",mapping))
        wrong=out/"hostile-metadict.aaf";meta_attack(wrong,source_aaf)
        neg["contradictory-metadict"]=reject(k,"ingest_verified_foreign_aaf_av_edit","property definition",**params(wrong,out/"meta-refused",mapping))
        owner=out/"hostile-metadict-owner.aaf";owner_attack(owner,source_aaf)
        neg["contradictory-property-owner"]=reject(k,"ingest_verified_foreign_aaf_av_edit","property definition",**params(owner,out/"owner-refused",mapping))
        if a.require_inspector:
            neg["inspector-contradictory-metadict"]=reject(k,"inspect_verified_foreign_aaf_av_edit","property definition",source_aaf=str(wrong),source_aaf_sha256=file_sha(wrong))
            neg["inspector-wrong-hash"]=reject(k,"inspect_verified_foreign_aaf_av_edit","identity",source_aaf=str(source_aaf),source_aaf_sha256="0"*64)
        badargs=params(source_aaf,out/"missing-mapping",mapping)
        badargs["sources"]=badargs["sources"][:-1];neg["missing-map"]=reject(k,"ingest_verified_foreign_aaf_av_edit","mapping",**badargs)
        badargs=params(source_aaf,out/"wrong-mapping",mapping);badargs["sources"][0]["file_slot_id"]=99
        neg["wrong-map"]=reject(k,"ingest_verified_foreign_aaf_av_edit","mapping",**badargs)
        badargs=params(source_aaf,out/"wrong-sha",mapping);badargs["sources"][0]["sha256"]="0"*64
        neg["wrong-sha"]=reject(k,"ingest_verified_foreign_aaf_av_edit","identity",**badargs)
        neg["occupied"]=reject(k,"ingest_verified_foreign_aaf_av_edit","already exists",**params(source_aaf,dest,mapping))
        # Source workstation folder offline. Actual admitted copies and original AAF
        # are fully self-contained; move detached directory and reload.
        offline=out/"original-workstation-offline";orig.rename(offline);relocated=out/"portable-relocated";dest.rename(relocated);dest=relocated;p=dest/"project.kimo"
        k.call("new_project",width=W,height=H,fps=25);k.call("load_project",path=str(p));assert pcm(k,"mix",expect_mix,START/25,"post_mix")==mix
        # Exact relink original AAF to a distinct reviewed path, then verified generic package closure.
        orig_id=m["original_aaf_asset_id"];aafcopy=dest/"relinked-original.aaf";shutil.copyfile(dest/"source.aaf",aafcopy)
        paths={orig_id:str(aafcopy)};plan=k.call("plan_verified_media_relink",paths=paths)
        assert k.call("apply_verified_media_relink",paths=paths,plan_id=plan["plan_id"])["relinked"]==1
        k.call("save_project",path=str(p));k.call("load_project",path=str(p))
        pack=out/"verified-collected";r=k.call("collect_verified_original_media",dest_dir=str(pack))
        assert r["verified_assets"]==5 and r["distinct_media_files"]==5
        k.call("inspect_verified_project_package",directory=str(pack),manifest_sha256=r["manifest_sha256"])
        k.call("open_verified_project_package",directory=str(pack),manifest_sha256=r["manifest_sha256"])
        assert pcm(k,"mix",expect_mix,START/25,"post_mix")==mix
        k.call("render_float_exr",time=(START+1)/25,path=str(warm));reopened=image(warm,expect_pic[1])[0];assert reopened["sha256"]==metrics[1]["sha256"]
        k.call("load_project",path=str(p))
    live=dest/next(s["relative_path"] for s in m["sources"] if s["file_mob_id"]==first["sound"]["file_mob_id"])
    st=first["sound"]["source_start_sample"]
    race_result=race(a,out,p,live,first["sound"]["clip_id"],q[0][st:st+3*APF],expect_mix,packs[0][st:st+APF],first["record_start_frame"])
    panel=Image.new("RGB",(1320,680),(12,18,30));draw=ImageDraw.Draw(panel)
    draw.text((20,12),"W41 native foreign AAF picture + linked stereo reconform",fill="white")
    draw.text((20,32),"Genuine independent pyaaf2 AAF | CC0 actual stock | explicit native 10-bit source / 25fps | exact linked 48k PCM24",fill="#a6cdf3")
    for j,i in enumerate((1,2,3,5,6,7,9,10)):
        x=20+(j%4)*325;y=60+(j//4)*235;panel.paste(thumbs[i],(x,y));draw.text((x,y+184),f"Record {START+i} | native verified source",fill="white")
    draw.text((20,545),"Actual paired AAF filler/source intervals; picture remains transparent during gaps, sound is exactly silent",fill="white")
    for i,(start,n,v,s) in enumerate(ROWS):
        x=20+int(1280*start/COUNT);w=int(1280*n/COUNT)
        draw.rectangle((x,570,x+w-3,602),fill="#30415a" if v is None else ["#3681bd","#ba7b43"][v[0]]);draw.rectangle((x,609,x+w-3,641),fill="#30415a" if s is None else ["#4caa85","#9b6ab5"][s[0]])
        draw.text((x+4,575),f"{start}..{start+n}",fill="white")
    panel.save(out/"foreign-aaf-native-panel.png")
    receipt={"engine_sha256":file_sha(a.engine),"foreign_AAF_sha256":file_sha(offline/"foreign-editor.aaf"),"composition_mob_id":comp,"composition_timecode":TC,"native_picture_source_words":2*N*W*H*2,"native_picture_frames":N*2,"picture_raster":metrics,
        "native_pcm_source_words":2*N*APF*2,"source_reads":audio,"mix":mix,"trim_audio":trim_audio,"trim_raster":trim_proof,"portable_reopened_raster":reopened,"refusals":neg,"race":race_result,"panel_sha256":file_sha(out/"foreign-aaf-native-panel.png")}
    (out/"proof.json").write_text(json.dumps(receipt,indent=2));print(json.dumps(receipt,indent=2),flush=True)
if __name__=="__main__":main()

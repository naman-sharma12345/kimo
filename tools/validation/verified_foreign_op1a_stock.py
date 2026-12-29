"""Native W40 foreign BBC BMX OP1a source admission, real stock and full-code oracle.
Independently authored MXF has no Kimo metadata. Controlled PCM is technical, no music.
"""
import argparse,base64,hashlib,json,os,shutil,struct,subprocess,wave
from pathlib import Path
import xml.etree.ElementTree as ET
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw
from verified_op1a_master_stock import W,H,PIX,FEED,VC3,APF,PROFILE,ROLE,NS,digest,tools,stock,chart,yuv_oracle,wav,klvs
from verified_vfr_stock import Kimo,KimoError,file_sha
from managed_native_aperture import MT_SHA,STOCK_SHA

START,N=7,4
TC="10:11:12:03"
TC_FRAMES=(10*3600+11*60+12)*25+3
PKEY="060e2b34010201010d01030115010c00"
LKEY="060e2b34010201010d01030116020100"
RKEY="060e2b34010201010d01030116020101"
def run(args):subprocess.run([str(x) for x in args],check=True)
def ff(a,source,*args):
    return subprocess.check_output([str(a.ffmpeg),"-v","error","-nostdin","-threads","2","-i",str(source),*args])
def make(a,out):
    assert file_sha(a.mount)==MT_SHA and file_sha(a.speed)==STOCK_SHA
    # Actual independent native coded sources, not a Kimo-authored picture print.
    feed=out/"source-feeder.yuv"
    with feed.open("xb") as f:
        for rgb in (stock(a.mount),stock(a.speed),chart()):
            f.write(b"".join(z.tobytes() for z in yuv_oracle(rgb)))
        # Strict legal YUV codes, but RGB signal legitimately leaves unit cube.
        f.write(np.full((H,W),400,dtype="<u2").tobytes())
        f.write(np.full((H,W//2),128,dtype="<u2").tobytes())
        f.write(np.full((H,W//2),896,dtype="<u2").tobytes())
    dnx=out/"independent-picture.dnx"
    run([a.ffmpeg,"-v","error","-nostdin","-f","rawvideo","-video_size",f"{W}x{H}",
         "-pixel_format","yuv422p10le","-framerate","25","-i",feed,"-an","-c:v","dnxhd","-b:v","185M","-pix_fmt","yuv422p10le","-threads:v","2","-f","dnxhd","-n",dnx])
    assert dnx.stat().st_size==VC3*N
    t=np.arange(N*APF,dtype=np.int64)
    q=np.stack([(t*104729+137)%(2**22)-2**21,(t*17389+7907)%(2**22)-2**21],axis=1)
    q[APF:2*APF,0]=0;q[2*APF:3*APF,1]=0;q[3*APF:]=0
    u=q.astype(np.uint32);packed=np.stack([u&255,(u>>8)&255,(u>>16)&255],axis=-1).astype("u1")
    audio=out/"independently-authored-stereo.wav";wav(audio,packed)
    labels=out/"speaker-map.txt"
    labels.write_text("0\nchL\nsgST, id=stereo1\n\n1\nchR\nsgST, id=stereo1, repeat=false\n")
    mxf=out/"independent-bbc-studio-master.mxf"
    run([a.bmx_writer,"--log-level","2","-t","op1a","-o",mxf,"-f","25","-y",TC,
         "--clip","Independent foreign post-house print","--track-map","mono","--track-mca-labels","smpte",labels,
         "-a","16:9","--signal-std","st274","--frame-layout","fullframe","--transfer-ch","bt709","--coding-eq","bt709","--color-prim","bt709",
         "--color-siting","cositing","--black-level","64","--white-level","940","--color-range","897","--vc3_1080p_1235",dnx,"--wave",audio])
    raw=ff(a,mxf,"-map","0:v:0","-an","-pix_fmt","yuv422p10le","-threads:v","2","-f","rawvideo","-")
    assert len(raw)==N*FEED
    # SDK and independent FFmpeg read actual produced physical source.
    xml=subprocess.check_output([str(a.bmx_reader),"--log-level","2","--check-complete","--check-end","--read-ess","--mca-detail","-i","--info-format","xml",str(mxf)])
    (out/"independent-bbc-report.xml").write_bytes(xml)
    root=ET.fromstring(xml);clip=root.find("b:clip",NS)
    assert clip.findtext("b:edit_rate",namespaces=NS)=="25/1"
    assert clip.find("b:duration",NS).get("count")==str(N)
    assert clip.findtext("b:start_timecodes/b:material",namespaces=NS)==TC
    assert root.findtext("b:checks/b:is_complete",namespaces=NS)=="true"
    for i,role in enumerate(("chL","chR")):
        tr=clip.findall("b:tracks/b:track",NS)[i+1].find("b:sound_descriptor",NS)
        assert tr.findtext("b:mca_labels/b:channel_summary",namespaces=NS)==role
        assert ff(a,mxf,"-map",f"0:a:{i}","-vn","-c:a","pcm_s24le","-f","s24le","-")==packed[:,i,:].tobytes()
    # Full lossy feeder-vs-source errors recorded; no fake lossless encode claim.
    errs=[]
    with feed.open("rb") as f:
        for i in range(N):
            want=np.frombuffer(f.read(FEED),"<u2");got=np.frombuffer(raw[i*FEED:(i+1)*FEED],"<u2")
            assert got[:PIX].min()>=64 and got[:PIX].max()<=940 and got[PIX:].min()>=64 and got[PIX:].max()<=960
            d=got.astype(np.int32)-want.astype(np.int32)
            errs.append({"max_abs_codes":int(abs(d).max()),"rmse_codes":float(np.sqrt(np.mean(d.astype(np.float64)**2)))})
    # Source native immutable MXF, author DNA, physical report, and feeder hash retained; huge redundant feeder discarded.
    feeder_sha=file_sha(feed);feed.unlink()
    return mxf,raw,q,packed,errs,feeder_sha

def oracle(raw,i):
    w=np.frombuffer(raw,dtype="<u2",count=FEED//2,offset=i*FEED);y=(w[:PIX].reshape(H,W).astype(np.float64)-64)/876
    def up(z):
        z=(z.reshape(H,W//2).astype(np.float64)-512)/896
        c=np.empty((H,W),np.float64);c[:,::2]=z;c[:,1:-1:2]=(z[:,:-1]+z[:,1:])*.5;c[:,-1]=z[:,-1]
        return c
    cb=up(w[PIX:PIX+PIX//2]);cr=up(w[PIX+PIX//2:]);r=y+1.5748*cr;b=y+1.8556*cb;g=(y-.2126*r-.0722*b)/.7152
    e=np.stack((r,g,b),axis=-1);x=np.empty((H,W,4),dtype="<f4");x[...,:3]=np.sign(e)*np.abs(e)**2.4;x[...,3]=1
    return x

def image(path,i,raw):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        h,c=f.header(),f.channels();assert set(c)==set("RGBA") and all(v.pixels.dtype==np.float32 for v in c.values())
        assert h["pixelAspectRatio"]==1. and h["whiteLuminance"]==100.
        got=np.stack([c[n].pixels.copy() for n in "RGBA"],axis=-1)
    want=oracle(raw,i);assert got.shape==want.shape and np.all(got[...,3]==1.)
    err=np.abs(got.astype(np.float64)-want.astype(np.float64))
    assert np.all(err<=2*np.abs(np.spacing(want)).astype(np.float64)),(i,float(err.max()),float(np.max(abs(got-want))))
    display=(np.clip(got[...,:3],0,1)**(1/2.4)*255+.5).astype("u1")
    thumb=Image.fromarray(display);thumb.thumbnail((640,360))
    return {"ordinal":i,"native_rgba_sha256":digest(got.tobytes()),"rgba_words":int(got.size),"max_abs_error":float(err.max()),
            "unequal_words":int(np.count_nonzero(got!=want)),"negative_rgb":int((got[...,:3]<0).sum()),"overunity_rgb":int((got[...,:3]>1).sum())},thumb

def read_pcm(k,id,q):
    result=[]
    for stage in ("source","post_filter"):
        r=k.call("read_samples",target=f"clip:{id}",start=0,end=len(q)/48000,channels="all",stage=stage,format="base64_f32le",max_samples=len(q))
        got=np.frombuffer(base64.b64decode(r["data"]),"<f4").reshape(2,-1)
        want=(q.T.astype(np.float64)/8388608).astype("<f4")
        np.testing.assert_array_equal(got,want)
        result.append({"stage":stage,"words":got.size,"sha256":digest(got.tobytes())})
    return result

def refuse(k,tool,reason=None,**kwargs):
    before=k.call("get_project")
    try:k.call(tool,**kwargs)
    except KimoError as e:
        assert reason is None or reason.lower() in str(e).lower(),(tool,reason,str(e))
        assert k.call("get_project")==before
        return {"tool":tool,"code":e.code,"message":str(e)}
    raise AssertionError(("unexpected success",tool,kwargs))
def iu(path,mxf,**more):
    return dict(source_path=str(mxf),source_sha256=file_sha(mxf),input_profile=PROFILE,audio_role=ROLE,record_start_frame=START,dest_dir=str(path),**more)
def mutate(path,at,data):
    old=path.stat();f=path.open("r+b");f.seek(at);was=f.read(len(data));f.seek(at);f.write(data);f.close();os.utime(path,ns=(old.st_atime_ns,old.st_mtime_ns))
    return was
def malformed(mxf,out):
    rows=klvs(mxf);made=[]
    def add(name,at,b):
        p=out/(name+".mxf");shutil.copyfile(mxf,p);mutate(p,at,b);made.append((name,p))
    pr=next((o,v) for o,k,v in rows if k=="060e2b34020501010d01020101050100")
    add("hostile-primer-count",pr[0]+20,b"\xff"*4)
    fo=next(o for o,k,v in rows if k.startswith("060e2b34020501010d0102010104"))
    add("hostile-footer-index-byte-count",fo+20+40,b"\xff"*8)
    ix=next((o,v) for o,k,v in rows if k=="060e2b34025301010d01020101100100")
    def local(row,tag):
        at=0
        while at<len(row[1]):
            t,n=struct.unpack_from(">HH",row[1],at);at+=4
            if t==tag:return row[0]+20+at
            at+=n
        raise AssertionError(tag)
    add("hostile-index-array-count",local(ix,0x3f09),b"\xff"*4)
    tcs=[(o,v) for o,k,v in rows if k=="060e2b34025301010d01010101011400"]
    assert len(tcs)==2
    add("contradictory-file-timecode",local(tcs[-1],0x1501),struct.pack(">Q",TC_FRAMES+1))
    return made

def race_proof(a,out,project,audio_path,aid,q,packed):
    """ actual external decoder launches while live original WAV is swapped.
    The private source is the sole consumed path. Race is controlled no malware."""
    if os.name!="posix":return {"skipped":"POSIX test wrapper"}
    helpers=out/"race-helpers";helpers.mkdir()
    live=audio_path;decoy=helpers/"decoy.wav";backup=helpers/"live-backup.wav"
    wav(decoy,np.zeros_like(packed))
    assert decoy.stat().st_size==live.stat().st_size and file_sha(decoy)!=file_sha(live)
    original_sha=file_sha(live);events=helpers/"decoder-events.jsonl"
    wrapper=helpers/"ffmpeg"
    wrapper.write_text("""#!/usr/bin/python3
import os,sys,subprocess,json,hashlib
from pathlib import Path
args=sys.argv[1:]
live=Path(os.environ['W40_RACE_LIVE']);decoy=Path(os.environ['W40_RACE_DECOY']);backup=Path(os.environ['W40_RACE_BACKUP'])
real=os.environ['W40_RACE_FFMPEG']
inputs=[args[i+1] for i,x in enumerate(args[:-1]) if x=='-i']
chosen=next((p for p in inputs if Path(p).name in ('source.wav','audio.wav')),None)
if chosen is None:sys.exit(subprocess.run([real,*args]).returncode)
os.replace(live,backup);os.replace(decoy,live)
try:
    with open(os.environ['W40_RACE_EVENTS'],'a') as f:
        f.write(json.dumps({'input':chosen,'live_during_decode_sha256':hashlib.sha256(live.read_bytes()).hexdigest()})+'\\n')
    code=subprocess.run([real,*args]).returncode
finally:
    os.replace(live,decoy);os.replace(backup,live)
sys.exit(code)
""")
    wrapper.chmod(0o700)
    env=dict(PATH=str(helpers)+os.pathsep+os.environ["PATH"],W40_RACE_LIVE=str(live),W40_RACE_DECOY=str(decoy),W40_RACE_BACKUP=str(backup),W40_RACE_FFMPEG=str(a.ffmpeg),W40_RACE_EVENTS=str(events))
    saved={k:os.environ.get(k) for k in env};os.environ.update(env)
    try:
        with Kimo(str(a.engine)) as k:
            k.call("load_project",path=str(project))
            result=read_pcm(k,aid,q)
            # Neutral existing mixer below limiter rails. Compare all actual selected
            # PCM samples; no native_pcm certification is attached.
            r=k.call("read_samples",target="mix",start=START/25,end=(START+N)/25,
                     channels="all",stage="post_mix",format="base64_f32le",max_samples=len(q))
            got=np.frombuffer(base64.b64decode(r["data"]),"<f4").reshape(2,-1)
            np.testing.assert_array_equal(got,(q.T.astype(np.float64)/8388608).astype("<f4"))
            # Actual bounded range path (not the whole mix) feeds 24-bit PCM
            # to the existing ProRes alpha movie delivery. Check complete words.
            movie=out/"immutable-pcm-range.mov"
            k.call("export_alpha",path=str(movie),format="prores4444",audio=True,start=START/25,end=(START+1)/25)
            actual=ff(a,movie,"-map","0:a:0","-vn","-c:a","pcm_s24le","-f","s24le","-")
            assert actual==packed[:APF].tobytes()
            assert file_sha(live)==original_sha
    finally:
        for key,val in saved.items():
            if val is None:os.environ.pop(key,None)
            else:os.environ[key]=val
    seen=[json.loads(x) for x in events.read_text().splitlines()]
    assert len(seen)>=4 and all(Path(x["input"]).name=="source.wav" and x["live_during_decode_sha256"]==file_sha(decoy) for x in seen)
    return {"actual_decoder_launches":len(seen),"events":seen,"source_reads":result,"mixed_words":int(got.size),
            "range_movie_pcm24_words":APF*2,"range_movie_sha256":file_sha(movie),"restored_original_sha256":original_sha}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","out","mount","speed","bmx-writer","bmx-reader","ffmpeg"):ap.add_argument("--"+key,type=Path,required=True)
    a=ap.parse_args()
    for key,item in vars(a).items():setattr(a,key,item.resolve())
    out=a.out;out.mkdir(parents=True,exist_ok=False);tools(a)
    mxf,raw,q,packed,quality,feeder_sha=make(a,out);assert len(raw)==N*FEED
    print("Independent BBC native source authored; actual FFmpeg complete decode + both PCM tracks agreed",flush=True)
    dest=out/"editable-native";rejected={};images=[];metrics=[]
    with Kimo(str(a.engine)) as k:
        observed=k.call("ingest_verified_foreign_op1a_source",**iu(dest,mxf))
        print("Native admission complete",observed,flush=True)
        assert observed["project_schema"]==36 and observed["source_timecode"]==TC and observed["source_edit_units"]==N and observed["linked"]
        assert observed["manifest_sha256"]==file_sha(dest/"manifest.json")
        m=json.loads((dest/"manifest.json").read_text());ed=m["editable"];p=(dest/"project.kimo")
        assert m["original_sha256"]==file_sha(mxf)==file_sha(dest/"original.mxf")
        assert m["source_audio"]["sample_frames"]==N*APF and m["source_audio"]["FL_pcm24_sha256"]==digest(packed[:,0,:].tobytes()) and m["source_audio"]["FR_pcm24_sha256"]==digest(packed[:,1,:].tobytes())
        assert m["source_audio"]["invented_bwf_recording_reference"] is False and ed["native_pcm_certificate_attached"] is False
        plate=dest/"picture.kimoyuv10";h=plate.read_bytes()
        assert h[:8]==b"KIMOVC10" and h[80:]==raw and h[40:72]==bytes.fromhex(file_sha(mxf))
        assert m["picture_sha256"]==file_sha(plate)==digest(h);del h
        with wave.open(str(dest/"audio.wav"),"rb") as w:
            assert (w.getnchannels(),w.getsampwidth(),w.getframerate(),w.getnframes())==(2,3,48000,N*APF)
            assert w.readframes(N*APF)==packed.tobytes()
        kl=klvs(mxf);pics=[(o,b) for o,key,b in kl if key==PKEY];ls=[b for _,key,b in kl if key==LKEY];rs=[b for _,key,b in kl if key==RKEY]
        assert len(pics)==len(ls)==len(rs)==N
        for i,row in enumerate(m["native_rows"]):
            assert row["source_ordinal"]==i and row["vc3_sha256"]==digest(pics[i][1])
            assert row["native_yuv10_sha256"]==digest(raw[i*FEED:(i+1)*FEED])
            assert row["fl_pcm24_sha256"]==digest(ls[i]) and row["fr_pcm24_sha256"]==digest(rs[i])
        assert m["physical"]["picture_klv_offsets"]==[o for o,_ in pics] and len(m["physical"]["body_partition_offsets"])==1
        k.call("load_project",path=str(p));links=k.call("inspect_av_links");print("Linked source",links,flush=True)
        group=ed["link"];gid=group["group_id"];aid=ed["audio_clip_id"]
        audio_proof=read_pcm(k,aid,q);print("Actual source + post-filter PCM exact",flush=True)
        exrs=out/"native-display-relative"
        r=k.call("export_scene_linear_exr_sequence",dest_dir=str(exrs),start_frame=START,frame_count=N,alpha_mode="straight")
        manifest=json.loads((exrs/"manifest.json").read_text());assert r["manifest_sha256"]==file_sha(exrs/"manifest.json")
        for i,row in enumerate(manifest["frames"]):
            arow,thumb=image(exrs/row["file"],i,raw);metrics.append(arow);images.append(thumb);print("Native FLOAT32 full raster",arow,flush=True)
        assert metrics[-1]["negative_rgb"]>0 and metrics[-1]["overunity_rgb"]>0
        k.call("edit_linked_av",group_id=gid,kind="trim_head",delta_frames=1)
        trimmed_audio=read_pcm(k,aid,q[APF:]);replayed=out/"trim-replay.exr"
        k.call("render_float_exr",time=(START+1)/25,path=str(replayed));trimmed=image(replayed,1,raw)[0]
        k.call("undo")
        k.call("save_project",path=str(p));k.call("load_project",path=str(p));read_pcm(k,aid,q)
        # Same-size restored-stat code and immutable original snapshot mutation, actual warm path.
        warm=out/"warm-replay.exr";k.call("render_float_exr",time=START/25,path=str(warm));warmsha=file_sha(warm)
        for name,path,offset in (("plate-same-stat",plate,80+28),("original-same-stat",dest/"original.mxf",pics[0][0]+20+100)):
            with path.open("rb") as f:f.seek(offset);b=f.read(1)
            was=mutate(path,offset,bytes([b[0]^1]))
            try:rejected[name]=refuse(k,"render_float_exr",None,time=START/25,path=str(warm));assert file_sha(warm)==warmsha
            finally:mutate(path,offset,was)
        k.call("new_project",width=W,height=H,fps=25)
        rejected["unbound"]=refuse(k,"import_media",None,path=str(plate))
        relocated=out/"relocated-native";dest.rename(relocated);dest=relocated;p=dest/"project.kimo"
        k.call("load_project",path=str(p));k.call("render_float_exr",time=START/25,path=str(warm))
        relocated_proof=image(warm,0,raw)[0];assert relocated_proof["native_rgba_sha256"]==metrics[0]["native_rgba_sha256"]
        read_pcm(k,aid,q)
        rejected["original-snapshot-inert"]=refuse(k,"add_clip","inert immutable snapshot",track_id=ed["picture_track_id"],
            source_type="media",asset_id=ed["original_snapshot_asset_id"],start=0,duration=1/25)
        rejected["schema-pin-edit"]=refuse(k,"unpin_original_media","OP1a",asset_ids=[ed["audio_asset_id"]])
        tampered=json.loads(p.read_text());tampered["kimo"]["schema_version"]=35
        wrong_schema=dest/"downgraded-schema35.kimo";wrong_schema.write_text(json.dumps(tampered))
        rejected["schema-downgrade"]=refuse(k,"load_project","schema",path=str(wrong_schema))
        # Exact verified relink of a derived native plate, distinct file path.
        copied=dest/"exact-relinked-code.kimoyuv10";shutil.copyfile(dest/"picture.kimoyuv10",copied)
        paths={ed["picture_asset_id"]:str(copied)}
        plan=k.call("plan_verified_media_relink",paths=paths);reply=k.call("apply_verified_media_relink",paths=paths,plan_id=plan["plan_id"])
        assert reply["relinked"]==1
        k.call("render_float_exr",time=START/25,path=str(warm));assert image(warm,0,raw)[0]["native_rgba_sha256"]==metrics[0]["native_rgba_sha256"]
        k.call("save_project",path=str(p));k.call("load_project",path=str(p))
        # Local audio read must reject even when only the original MXF provenance changed.
        orig=dest/"original.mxf";at=pics[0][0]+20+100
        with orig.open("rb") as f:f.seek(at);b=f.read(1)
        was=mutate(orig,at,bytes([b[0]^1]))
        try:
            rejected["audio-original-same-stat"]=refuse(k,"read_samples","full content identity",target=f"clip:{aid}",start=0,end=1/25,
                channels="all",stage="source",format="base64_f32le")
            rejected["mix-original-same-stat"]=refuse(k,"read_samples","full content identity",target="mix",start=START/25,end=(START+1)/25,
                channels="all",stage="post_mix",format="base64_f32le")
        finally:mutate(orig,at,was)
        # Native package closure includes immutable original plus BOTH derived native assets.
        pack=out/"portable-package";pack_reply=k.call("collect_verified_original_media",dest_dir=str(pack));print("Portable package",pack_reply,flush=True)
        copies=[x for x in pack.rglob("*") if x.is_file()];assert any(file_sha(x)==file_sha(mxf) for x in copies if x.stat().st_size==mxf.stat().st_size)
        assert any(file_sha(x)==m["picture_sha256"] for x in copies if x.stat().st_size==m["picture_bytes"])
        assert any(file_sha(x)==m["audio_sha256"] for x in copies if x.stat().st_size==m["audio_bytes"])
        assert pack_reply["verified_assets"]==3
        rep=k.call("inspect_verified_project_package",directory=str(pack),manifest_sha256=pack_reply["manifest_sha256"])
        k.call("open_verified_project_package",directory=str(pack),manifest_sha256=pack_reply["manifest_sha256"])
        read_pcm(k,aid,q);k.call("render_float_exr",time=START/25,path=str(warm))
        assert image(warm,0,raw)[0]["native_rgba_sha256"]==metrics[0]["native_rgba_sha256"]
        k.call("load_project",path=str(p))
        rejected["occupied"]=refuse(k,"ingest_verified_foreign_op1a_source",None,**iu(dest,mxf))
        bad=iu(out/"wrong-hash",mxf);bad["source_sha256"]="0"*64
        rejected["wrong-hash"]=refuse(k,"ingest_verified_foreign_op1a_source",None,**bad)
        malformed_rows=malformed(mxf,out)
        reasons={"hostile-primer-count":"primer count/allocation extent","hostile-footer-index-byte-count":"footer index/header allocation extent",
            "hostile-index-array-count":"CBE delta entry shape","contradictory-file-timecode":"material/file-source timecode differs"}
        for name,f in malformed_rows:
            target=out/(name+"-refused");rejected[name]=refuse(k,"ingest_verified_foreign_op1a_source",reasons[name],**iu(target,f));assert not target.exists()
        oversize=out/"oversized-sparse.mxf"
        with oversize.open("wb") as f:f.truncate(256<<20)
        bad=iu(out/"oversize-refused",mxf);bad["source_path"]=str(oversize)
        rejected["oversized"]=refuse(k,"ingest_verified_foreign_op1a_source","byte extent",**bad);oversize.unlink()
        if os.name=="posix":
            symlink=out/"untrusted-symlink.mxf";symlink.symlink_to(mxf)
            rejected["symlink"]=refuse(k,"ingest_verified_foreign_op1a_source",None,**iu(out/"symlink-refused",symlink))
            fifo=out/"untrusted-fifo.mxf";os.mkfifo(fifo)
            bad=iu(out/"fifo-refused",mxf);bad["source_path"]=str(fifo)
            rejected["fifo"]=refuse(k,"ingest_verified_foreign_op1a_source",None,**bad)
            # Do not retain active named pipes or symlinks in portable proof archives.
            fifo.unlink();symlink.unlink()
    # No external SDK configuration: malformed recovered files must fail in
    # physical preflight for the exact structural reason, not missing SDK.
    keys=[key for key in os.environ if key.startswith("KIMO_OP1A_")]
    saved={key:os.environ.pop(key) for key in keys}
    try:
        with Kimo(str(a.engine)) as k:
            for name,f in malformed_rows:
                rejected[name+"-before-SDK"]=refuse(k,"ingest_verified_foreign_op1a_source",reasons[name],**iu(out/(name+"-pre-sdk-refused"),f))
    finally:os.environ.update(saved)
    races=race_proof(a,out,p,dest/"audio.wav",aid,q,packed)
    panel=Image.new("RGB",(1320,870),(15,21,32));d=ImageDraw.Draw(panel)
    d.text((20,16),"W40 actual native foreign OP1a editorial admission",fill="white")
    d.text((20,37),"BBC-authored 1080p25 VC-3 + exact PCM24 | complete independent FFmpeg and OpenEXR raster oracle",fill="#aad4fc")
    for i,im in enumerate(images):
        x=20+(i%2)*650;y=65+(i//2)*390;panel.paste(im,(x,y));d.text((x,y+365),f"{['CC0 Mount Hood','CC0 speedboat','Independent technical chart','Signed/overwhite legal YUV'][i]} | source {i}",fill="white")
    d.text((20,851),f"{N*FEED//2:,} native YUV words | {N*H*W*4:,} FLOAT32 words | {N*APF*2:,} PCM24 words | timecode {TC}",fill="white")
    panel.save(out/"foreign-op1a-native-panel.png")
    receipt={"engine_sha256":file_sha(a.engine),"original_mxf_sha256":file_sha(mxf),"source_feeder_sha256":feeder_sha,
      "source_author":"Independent BBC BMX raw2bmx, no Kimo manifest","source_timecode":TC,"frame_count":N,"full_native_code_words":N*FEED//2,
      "full_pcm24_words":q.size,"decoded_encoding_loss":quality,"native_rgba":metrics,"audio":audio_proof,"trimmed_audio":trimmed_audio,
      "trimmed_raster":trimmed,"relocated_raster":relocated_proof,"immutable_audio_race":races,"refusals":rejected,"panel_sha256":file_sha(out/"foreign-op1a-native-panel.png")}
    (out/"proof.json").write_text(json.dumps(receipt,indent=2));print(json.dumps(receipt,indent=2),flush=True)
if __name__=="__main__":main()

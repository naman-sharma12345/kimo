"""Atomic BWF-compatible 5.1 float bus taps; actual PCM/FFmpeg and TAR proof."""
import copy,json,math,os,struct,subprocess,tarfile,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused,TICK

BASE=1<<23
N=TICK(15)
ORIGIN=172800000
KEY="../voice\\detector"
HALF=-20*math.log10(2)

def f32(x):return struct.unpack("<f",struct.pack("<f",x))[0]

def data_chunks(raw):
    assert raw[:4]==b"RIFF" and raw[8:12]==b"WAVE"
    assert struct.unpack_from("<I",raw,4)[0]==len(raw)-8
    chunks={};at=12
    while at+8<=len(raw):
        name=raw[at:at+4];size=struct.unpack_from("<I",raw,at+4)[0]
        assert at+8+size<=len(raw)
        chunks[name]=raw[at+8:at+8+size];at+=8+size+(size%2)
    assert at==len(raw)
    return chunks

def unpack(path,d):
    result={}
    with tarfile.open(path,"r:") as t:
        names=t.getnames()
        assert len(names)==len(set(names)) and all(n in {"stem-01.wav","stem-02.wav","stem-03.wav","master-input.wav","master.wav","manifest.json"} for n in names)
        assert all(x.isfile() for x in t.getmembers())
        manifest=json.load(t.extractfile("manifest.json"));frames=manifest["sample_frames"]
        for m in manifest["members"]:
            name=m["file"];raw=t.extractfile(name).read();chunks=data_chunks(raw)
            assert struct.unpack_from("<Q",chunks[b"bext"],338)[0]==manifest["time_reference_samples"]
            fmt=chunks[b"fmt "]
            assert struct.unpack_from("<HHI",fmt)==(0xfffe,6,48000)
            assert struct.unpack_from("<I",fmt,20)[0]==0x60f
            sample_bytes=4 if m["encoding"]=="float32" else 3
            assert fmt[24]==(3 if sample_bytes==4 else 1)
            if sample_bytes==4:assert struct.unpack("<I",chunks[b"fact"])[0]==frames
            assert len(chunks[b"data"])==frames*6*sample_bytes
            wave=d/name;wave.write_bytes(raw)
            codec,fmt=("pcm_f32le","f32le") if sample_bytes==4 else ("pcm_s24le","s24le")
            pcm=subprocess.check_output(["ffmpeg","-v","error","-i",str(wave),"-map","0:a:0","-c:a",codec,"-f",fmt,"-"])
            assert pcm==chunks[b"data"],(name,"independent FFmpeg decode differs")
            result[name]=pcm
        assert set(names)==set(result)|{"manifest.json"}
    return manifest,result

def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=30000/1001)
    def get_track(name,markers,volume=1):
        p=d/(name+".wav");source(p,6,markers)
        aid=c("import_media",path=str(p))["asset_id"]
        clip=c("add_audio_clip",asset_id=aid,start=0,duration=N/48000)
        c("set_audio",clip_id=clip["clip_id"],volume=volume)
        return clip["track_id"]
    bed=get_track("src-bed",[(i,ch,v) for i in range(N) for ch,v in [(0,BASE*3//4),(1,-BASE//4),(3,BASE//8)]],2)
    key=get_track("src-key",[(i,0,BASE//2) for i in range(9000,9050)]+[(i,3,BASE*3//4) for i in range(N)])
    compressor={"kind":"compressor","key_bus":KEY,"ratio":2,"threshold_db":-20,"knee_db":0,
                "attack_ms":0,"release_ms":0,"lookahead_ms":2}
    graph={"routes":[{"track_id":bed,"source":"native_5_1","bus":"bed"},
                     {"track_id":key,"source":"native_5_1","bus":KEY}],
           "buses":[{"id":"bed","stage":{"inserts":[{"kind":"fir","coeffs":[.25,.5,.25]},compressor]},
                      "sends":[{"bus":"room","gain":{"db":HALF}}]},
                    {"id":KEY,"detector_only":True,"stage":{"gain":{"db":HALF}}},
                    {"id":"room","stage":{"gain":{"db":HALF}}}],
           "master":{"gain":{"db":HALF}}}
    c("set_surround_mix",graph=graph)
    save=c("inspect_surround_mix")
    opts={"buses":[KEY,"bed","room"],"master_input":True,"timeline_origin_samples":str(ORIGIN)}
    whole=d/"whole.tar";reply=c("export_surround_stems",path=str(whole),**opts)
    m,data=unpack(whole,d)
    assert reply["archive_bytes"]==whole.stat().st_size
    assert m==reply["manifest"] and m["sample_frames"]==N and m["time_reference_samples"]==ORIGIN
    by={x["file"]:x for x in m["members"]}
    assert by["stem-01.wav"]["tap"]["detector_only"] and by["stem-01.wav"]["tap"]["bus_id"]==KEY
    assert by["stem-01.wav"]["tap"]["destination"] is None
    assert by["master-input.wav"]["tap"]["kind"]=="pre_master_sum"
    # Independent per-sample analytic result. FIR has zero padding only at
    # programme ends; lookahead covers [i,i+96]. The key LFE is not selected.
    g=math.sqrt(.1/.25)
    bed_ref=bytearray();room_ref=bytearray();mix_ref=bytearray();key_ref=bytearray()
    for i in range(N):
        edge=.75 if i in [0,N-1] else 1.
        duck=g if 9000-96<=i<9050 else 1.
        x=[f32(v*edge*duck) for v in (1.5,-.5,0.,.25,0.,0.)]
        y=[f32(v*.25) for v in x]
        z=[f32(a+b) for a,b in zip(x,y)]
        bed_ref+=struct.pack("<6f",*x);room_ref+=struct.pack("<6f",*y);mix_ref+=struct.pack("<6f",*z)
        key_ref+=struct.pack("<6f",.25 if 9000<=i<9050 else 0.,0.,0.,.375,0.,0.)
    assert data["stem-01.wav"]==key_ref
    for name,want in [("stem-02.wav",bed_ref),("stem-03.wav",room_ref),("master-input.wav",mix_ref)]:
        got=list(struct.iter_unpack("<f",data[name]));expected=list(struct.iter_unpack("<f",want))
        assert max(abs(a[0]-b[0]) for a,b in zip(got,expected))<2e-7,name
    assert max(v[0] for v in struct.iter_unpack("<f",data["stem-02.wav"]))>1.
    # Same render implementation as standalone master, exact post-quantizer.
    standalone=d/"standalone.wav";c("export_surround_master",path=str(standalone))
    check=subprocess.check_output(["ffmpeg","-v","error","-i",str(standalone),"-c:a","pcm_s24le","-f","s24le","-"])
    assert data["master.wav"]==check
    left,right=3,11;start,end=TICK(left),TICK(right)
    cropped=d/"crop.tar";c("export_surround_stems",path=str(cropped),start_frame=left,end_frame=right,**opts)
    cm,cdata=unpack(cropped,d);assert cm["start_sample"]==start and cm["time_reference_samples"]==ORIGIN+start
    for name in data:
        stride=18 if name=="master.wav" else 24
        assert cdata[name]==data[name][start*stride:end*stride],name
    previous=whole.read_bytes()
    # The minimum footprint catches very small caps before rendering; a
    # near-final limit still refuses the complete archive, never replaces
    # an existing successful package, and returns a precise output size.
    for limit in ["1",str(len(previous)-1)]:
        refused(lambda:c("export_surround_stems",path=str(whole),overwrite=True,
            max_archive_bytes=limit,**opts),"max_archive_bytes")
        assert whole.read_bytes()==previous
    refused(lambda:c("export_surround_stems",path=str(whole),overwrite=True,buses=["missing"]),"unknown")
    assert whole.read_bytes()==previous
    refused(lambda:c("export_surround_stems",path=str(whole),overwrite=True,**opts,
        delivery={"mode":"verify","target_lufs":0,"max_true_peak_dbtp":-20}),"target not met")
    assert whole.read_bytes()==previous
    assert c("inspect_surround_mix")==save
    over=copy.deepcopy(graph);over["master"]={};c("set_surround_mix",graph=over)
    refused(lambda:c("export_surround_stems",path=str(whole),overwrite=True,**opts),"full scale")
    assert whole.read_bytes()==previous
    float_only=d/"float-only.tar"
    c("export_surround_stems",path=str(float_only),include_master=False,**opts)
    fm,fd=unpack(float_only,d)
    assert set(fd)==set(data)-{"master.wav"}
    for name in fd:assert fd[name]==data[name]
    refused(lambda:c("export_surround_stems",path=str(d/"invalid.tar"),include_master=False,delivery={"mode":"analyze"},**opts),"include_master")
    refused(lambda:c("export_surround_stems",path=str(d/"invalid.tar"),buses=["bed"],
        timeline_origin_samples="4147200000"),"one 48 kHz timeline day")
    print(json.dumps({"sample_frames":N,"crop_frames":end-start,"time_reference_samples":cm["time_reference_samples"],
                      "unclipped_float":True,"detector_key_non_audible":True,"exact_reference_pcm24":True,
                      "old_archive_preserved_on_late_delivery_failure":True}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-stem-package-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

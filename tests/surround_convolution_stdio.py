"""Actual pinned IR convolution: direct sample oracle, crop, and transactional refusal."""
import array,copy,json,math,os,struct,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused
from surround_stems_stdio import unpack

RATE=48000
BASE=1<<23
N=38400
LENGTH=3001
ANCHOR=17

def floats(raw):
    x=array.array("f");x.frombytes(raw)
    if os.sys.byteorder!="little":x.byteswap()
    return x

def wave_float(path,kernels,rate=RATE,mask=0x60f):
    ch=len(kernels);n=len(kernels[0])
    assert all(len(k)==n for k in kernels)
    if ch==1:
        fmt=struct.pack("<HHIIHH",3,1,rate,rate*4,4,32)
    else:
        fmt=struct.pack("<HHIIHHHHI16s",0xfffe,ch,rate,rate*ch*4,ch*4,32,22,32,mask,
                        bytes.fromhex("0300000000001000800000aa00389b71"))
    data=b"".join(struct.pack("<f",kernels[c][i]) for i in range(n) for c in range(ch))
    chunk=lambda id,payload:id+struct.pack("<I",len(payload))+payload+bytes(len(payload)%2)
    body=b"WAVE"+chunk(b"fmt ",fmt)+chunk(b"fact",struct.pack("<I",n))+chunk(b"data",data)
    path.write_bytes(b"RIFF"+struct.pack("<I",len(body))+body)

def independent(marks,kernels,anchor,wet,wet_db):
    # Independent time-domain sparse response: each input impulse
    # contributes to every nonzero tap in its channel and the dry path.
    expected=[0.]*(N*6)
    for sample,ch,amplitude in marks:
        v=amplitude/BASE
        expected[sample*6+ch]+=v*(1.-wet)
        h=kernels[0 if len(kernels)==1 else ch]
        for j,tap in enumerate(h):
            n=sample+j-anchor
            if tap and 0<=n<N:
                expected[n*6+ch]+=v*tap*wet*10**(wet_db/20.)
    return expected

def assert_float_oracle(raw,expected):
    x=floats(raw)
    assert len(x)==len(expected)
    err=max(abs(a-b) for a,b in zip(x,expected))
    assert err<1e-7,err
    return err

def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    # Source is six independently placed synthetic test impulses, including
    # several around overlap hops and a last-sample boundary.
    marks=[(35+ch*5000,ch,(-1)**ch*(BASE//8)) for ch in range(6)]
    marks += [(5191,0,BASE//4),(5192,5,-BASE//8),(10383,2,BASE//8),(N-1,3,BASE//8)]
    src=d/"impulses.wav";source(src,6,marks)
    a=c("import_media",path=str(src))["asset_id"]
    track=c("add_audio_clip",asset_id=a,start=0,duration=N/RATE)["track_id"]
    kernels=[[0.]*LENGTH for _ in range(6)]
    for ch,h in enumerate(kernels):
        for j,tap in [(0,.125),(ANCHOR+ch*23,.5),(850+ch*29,-.25),(3000,.0625)]:h[j]=tap
    ir=d/"diagonal-ir.wav";wave_float(ir,kernels)
    ir_asset=c("import_media",path=str(ir))["asset_id"]
    inspect=c("inspect_surround_ir",asset_id=ir_asset)
    assert inspect["layout"]=="5.1(side)_diagonal" and inspect["ir_frames"]==LENGTH
    assert inspect["first_nonzero_sample"]==[0]*6 and inspect["channels"]==6
    conv=dict(inspect["insert"],anchor_sample=ANCHOR,wet=.75,wet_gain_db=0.)
    graph={"routes":[{"track_id":track,"source":"native_5_1","bus":"room"}],
           "buses":[{"id":"room","stage":{"inserts":[conv]}}]}
    def tap(name,**kw):
        path=d/(name+".tar")
        c("export_surround_stems",path=str(path),buses=["room"],master_input=True,include_master=False,**kw)
        m,data=unpack(path,d)
        assert data["stem-01.wav"]==data["master-input.wav"]
        return path,data["stem-01.wav"]
    c("set_surround_mix",graph=graph);snapshot=c("inspect_surround_mix")
    full,raw=tap("diagonal")
    expected=independent(marks,kernels,ANCHOR,.75,0.)
    err=assert_float_oracle(raw,expected)
    _,cut=tap("crop",start_frame=4,end_frame=16)
    assert cut==raw[4*1920*24:16*1920*24]
    out=d/"master.wav";c("export_surround_master",path=str(out))
    pcm=subprocess.check_output(["ffmpeg","-v","error","-i",str(out),"-f","s24le","-c:a","pcm_s24le","-"])
    assert pcm==b"".join(round(v*BASE).to_bytes(3,"little",signed=True) for v in expected)
    save=d/"convolution.kimo";c("save_project",path=str(save))
    saved=json.loads(save.read_text());assert saved["kimo"]["schema_version"]==11
    old=copy.deepcopy(saved);old["kimo"]["schema_version"]=10
    oldpath=d/"old-reader.kimo";oldpath.write_text(json.dumps(old))
    refused(lambda:c("load_project",path=str(oldpath)),"schema_version 11")
    assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=25);c("load_project",path=str(save))
    assert c("inspect_surround_mix")==snapshot
    _,again=tap("reload");assert again==raw

    # An unchanged-size/mtime edit must invalidate the actual pinned IR.
    original=ir.read_bytes();stat=ir.stat()
    altered=bytearray(original);altered[-4:]=struct.pack("<f",.125)
    ir.write_bytes(altered);os.utime(ir,ns=(stat.st_atime_ns,stat.st_mtime_ns))
    prior=full.read_bytes()
    refused(lambda:c("export_surround_stems",path=str(full),buses=["room"],include_master=False,overwrite=True),"SHA256")
    assert full.read_bytes()==prior
    refused(lambda:c("set_surround_mix",graph=graph),"SHA256")
    assert c("inspect_surround_mix")==snapshot
    ir.write_bytes(original)
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["anchor_sample"]=LENGTH
    refused(lambda:c("set_surround_mix",graph=bad),"within the actual IR")
    assert c("inspect_surround_mix")==snapshot
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["asset_id"]="absent"
    refused(lambda:c("set_surround_mix",graph=bad),"missing convolution IR asset")

    # Mono uses the same independent kernel on each speaker. Route-stage
    # processing clears the old submix insert, leaving one processor.
    mono=[[0.5,0.,0.,-.25]+[0.]*1023+[.125]]
    mono_path=d/"mono-ir.wav";wave_float(mono_path,mono)
    mid=c("import_media",path=str(mono_path))["asset_id"]
    mi=c("inspect_surround_ir",asset_id=mid)
    assert mi["layout"]=="mono_common"
    conv=dict(mi["insert"],wet=1.,anchor_sample=3)
    mono_graph={"routes":[{"track_id":track,"source":"native_5_1","bus":"room","stage":{"inserts":[conv]}}],
                "buses":[{"id":"room"}]}
    c("set_surround_mix",graph=mono_graph);_,mr=tap("mono")
    me=independent(marks,mono,3,1.,0.)
    merr=assert_float_oracle(mr,me)
    mono_graph["routes"][0]["stage"]["inserts"][0]["wet"]=0.
    c("set_surround_mix",graph=mono_graph);_,dry=tap("exact-dry")
    dry_ref=[0.]*(N*6)
    for i,ch,a in marks:dry_ref[i*6+ch]+=a/BASE
    assert dry==b"".join(struct.pack("<f",v) for v in dry_ref)
    print(json.dumps({"diagonal_max_abs_error":err,"mono_max_abs_error":merr,"exact_frame_crop":True,
                      "exact_pcm24_master":True,"exact_reload_and_dry":True,"same_size_mtime_mutation_refused":True,
                      "previous_archive_preserved":True,"minimum_reader_schema":11}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-convolution-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

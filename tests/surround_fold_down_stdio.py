"""Actual authored 5.1-to-stereo/mono reference delivery and independent PCM oracle.
All audio is original deterministic technical test signals (no music/recordings).
Use --oracle-only for the independent WAV/FFmpeg backend fixture without Kimo.
"""
import hashlib,json,math,os,struct,subprocess,sys,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused,TICK
from surround_delivery_stdio import source,decode,ffmpeg_meter

RATE=48000
FPS=30000/1001
F=31
N=TICK(F)  # 49,649 is deliberately odd: mono PCM24 requires a RIFF pad.
BASE=1<<23
SOURCE_GAIN=-1.5
ROWS={"stereo":((10000,0,7071,0,7071,0),(0,10000,7071,0,0,7071)),
      "mono":((7071,7071,10000,0,5000,5000),)}
CHANNELS={"stereo":["FL","FR"],"mono":["FC"]}
MASK={"stereo":3,"mono":4}

def wave(i):
    if i<1000:
        x=[0.]*6
        for ch in range(6):
            if i==20+100*ch:x[ch]=(-1)**ch*(ch+1)/64
        if i==800:x[0],x[1]=.125,-.125
        if i==801:x[4],x[5]=.125,-.125
        return x
    taper=max(0.,min(1.,(i-1000)/960,(N-i)/960))
    return [taper*a*math.sin(math.tau*f*i/RATE) for a,f in
            [(0.09,1000),(0.07,1200),(0.05,800),(0.24,200),(0.06,500),(0.04,600)]]

def oracle(six,layout,gain_db=0.):
    assert len(six)%18==0
    gain=10**(gain_db/20.)
    out=bytearray()
    for start in range(0,len(six),18):
        x=[int.from_bytes(six[start+3*j:start+3*j+3],"little",signed=True) for j in range(6)]
        for row in ROWS[layout]:
            n=sum(a*b for a,b in zip(x,row))
            # Exact rational nearest, ties away from zero for unity gain.
            # Independent of Rust float conversion and the WAV writer.
            if gain_db==0.:
                assert abs(n)<=10000*BASE
                q=(abs(n)+5000)//10000
            else:
                v=abs(n)*gain/10000
                assert v<=BASE
                q=math.floor(v+.5)
            if n<0:q=-q
            q=max(-BASE,min(BASE-1,q))
            out+=q.to_bytes(3,"little",signed=True)
    return bytes(out)

def exact_wav(path,layout,payload):
    n=len(ROWS[layout]);align=3*n
    assert len(payload)%align==0
    pad=b"\0" if len(payload)%2 else b""
    guid=bytes.fromhex("0100000000001000800000aa00389b71")
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,n,RATE,RATE*align,align,24,22,24,MASK[layout],guid)
    path.write_bytes(b"RIFF"+struct.pack("<I",60+len(payload)+len(pad))+b"WAVEfmt "+
        struct.pack("<I",40)+fmt+b"data"+struct.pack("<I",len(payload))+payload+pad)

def inspect_wav(path,layout,expected):
    meta=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(path)]))["streams"]
    assert len(meta)==1
    s=meta[0];stride=3*len(ROWS[layout]);n=len(expected)//stride
    assert (s["codec_name"],s["channel_layout"],s["channels"],s["sample_rate"],s["duration_ts"],s["bits_per_sample"])==(
        "pcm_s24le",layout,len(ROWS[layout]),"48000",n,24),s
    actual=decode(path);assert actual==expected,(layout,len(actual),len(expected))
    whole=path.read_bytes();pad=len(expected)%2
    assert whole[:4]==b"RIFF" and len(whole)==68+len(expected)+pad
    assert struct.unpack_from("<I",whole,4)[0]==len(whole)-8
    assert struct.unpack_from("<I",whole,40)[0]==MASK[layout]
    assert struct.unpack_from("<I",whole,64)[0]==len(expected)
    assert whole[68:68+len(expected)]==expected
    if pad:assert whole[-1:]==b"\0"
    return s

def peak_db(data,chans):
    peaks=[0]*chans
    for i in range(0,len(data),3):
        ch=i//3%chans;peaks[ch]=max(peaks[ch],abs(int.from_bytes(data[i:i+3],"little",signed=True)))
    return [20*math.log10(x/BASE) if x else None for x in peaks]

def check_metrics(m,path,layout,payload):
    ch=len(ROWS[layout]);p=peak_db(payload,ch)
    assert m["sample_frames"]==len(payload)//(ch*3)
    assert len(m["sample_peak_dbfs_per_channel"])==ch and len(m["true_peak_dbtp_per_channel"])==ch
    for a,b in zip(m["sample_peak_dbfs_per_channel"],p):
        assert a==b if b is None else abs(a-b)<1e-10,(a,b)
    tp=m["true_peak_dbtp_per_channel"]
    assert m["true_peak_dbtp"]==max(x for x in tp if x is not None)
    assert m["true_peak_dbtp"]>=m["sample_peak_dbfs"]
    li,fp=ffmpeg_meter(path)
    assert abs(m["integrated_lufs"]-li)<=.1,(m["integrated_lufs"],li)
    assert abs(m["true_peak_dbtp"]-fp)<=.20,(m["true_peak_dbtp"],fp)
    return [li,fp]

def oracle_only(d):
    src=d/"source.wav";source(src,N,wave);six=decode(src)
    report={}
    for layout in ROWS:
        expected=oracle(six,layout);path=d/f"{layout}.wav";exact_wav(path,layout,expected)
        inspect_wav(path,layout,expected)
        report[layout]={"samples":len(expected)//(3*len(ROWS[layout])),"sha256":hashlib.sha256(expected).hexdigest(),"ffmpeg_meter":ffmpeg_meter(path)}
    # Isolated speaker and phase decoy tests are independent of Kimo.
    assert oracle(b"\0"*9+(BASE//2).to_bytes(3,"little",signed=True)+b"\0"*6,"stereo")==b"\0"*6
    assert oracle(b"\0"*9+(BASE//2).to_bytes(3,"little",signed=True)+b"\0"*6,"mono")==b"\0"*3
    print("INDEPENDENT BACKEND ORACLE (not Kimo execution): "+json.dumps(report))

def proof(k,d):
    c=k.call
    def program(label,frames,generator,graph=None):
        c("new_project",width=64,height=64,fps=FPS)
        src=d/f"{label}-source.wav";source(src,TICK(frames)+16,generator)
        a=c("import_media",path=str(src))["asset_id"]
        t=c("add_audio_clip",asset_id=a,start=0,duration=frames/FPS)["track_id"]
        g={"routes":[{"source":"native_5_1","track_id":t}]}
        if graph:g.update(graph)
        return g
    stereo=d/"stereo.wav";mono=d/"mono.wav"
    g=program("normal",F,wave,{"master":{"gain":{"db":-2},"channel_gain_db":[0,0,-3,0,-4,-4]},"limiter_ceiling_db":-6})
    refused(lambda:c("export_surround_fold_down",path=str(stereo),layout="stereo"),"author surround_mix")
    assert not stereo.exists()
    c("set_surround_mix",graph=g);saved=c("get_project")
    original=d/"source-master.wav"
    r=c("export_surround_master",path=str(original),output_gain_db=SOURCE_GAIN,delivery={"mode":"analyze"})
    six=decode(original);assert len(six)==N*18 and r["sample_frames"]==N
    assert six!=decode(d/"normal-source.wav")[:N*18]
    results={}
    for layout,path in [("stereo",stereo),("mono",mono)]:
        expected=oracle(six,layout)
        opts={"source_gain_db":SOURCE_GAIN,"source_delivery":{"mode":"analyze"}}
        q=c("export_surround_fold_down",path=str(path),layout=layout,**opts)
        assert q["audio_mix"]=="authored_surround_fold_down" and q["layout"]==layout and not q["lfe_included"]
        assert q["channel_order"]==CHANNELS[layout] and q["matrix"]==[[i/10000 for i in row] for row in ROWS[layout]]
        assert q["sample_frames"]==N and q["start_sample"]==0 and q["bits"]==24 and q["rate"]==RATE
        assert q["source_pcm24_sha256"]==hashlib.sha256(six).hexdigest()
        assert q["pcm24_sha256"]==hashlib.sha256(expected).hexdigest()
        assert q["source_master"]["authored_graph"] and "path" not in q["source_master"]
        assert q["source_master"]["delivery"]==r["delivery"]
        inspect_wav(path,layout,expected)
        m=q["delivery"]["measurements"];ind=check_metrics(m,path,layout,expected)
        stride=len(ROWS[layout])*3
        # LFE-only marker vanishes completely; mono phase cancellation is
        # also an exact zero at the opposing FL/FR and SL/SR markers.
        assert expected[320*stride:321*stride]==bytes(stride)
        if layout=="mono":assert expected[800*stride:802*stride]==bytes(2*stride)
        crop=d/f"{layout}-crop.wav";f0,f1=3,13;lo,hi=TICK(f0),TICK(f1)
        qr=c("export_surround_fold_down",path=str(crop),layout=layout,start_frame=f0,end_frame=f1,source_gain_db=SOURCE_GAIN)
        assert qr["start_sample"]==lo and qr["sample_frames"]==hi-lo
        assert qr["source_pcm24_sha256"]==hashlib.sha256(six[lo*18:hi*18]).hexdigest()
        inspect_wav(crop,layout,expected[lo*stride:hi*stride])
        check=d/f"{layout}-verified.wav"
        c("export_surround_fold_down",path=str(check),layout=layout,**opts,delivery={"mode":"verify","target_lufs":m["integrated_lufs"],"tolerance_lu":.02,"max_true_peak_dbtp":-1})
        assert check.read_bytes()==path.read_bytes()
        prior=path.read_bytes()
        refused(lambda:c("export_surround_fold_down",path=str(path),layout=layout,**opts),"exists")
        refused(lambda:c("export_surround_fold_down",path=str(path),layout=layout,overwrite=True,**opts,delivery={"mode":"verify","target_lufs":-1,"tolerance_lu":.02}),"target not met")
        refused(lambda:c("export_surround_fold_down",path=str(path),layout=layout,overwrite=True,source_delivery={"mode":"verify","target_lufs":-1,"tolerance_lu":.02}),"target not met")
        refused(lambda:c("export_surround_fold_down",path=str(path),layout=layout,overwrite=True,delivery={"mode":"normalize_gain","target_lufs":-23}),"explicit output_gain_db")
        assert path.read_bytes()==prior
        results[layout]={"frames":N,"sha256":q["pcm24_sha256"],"exact_pcm":True,"exact_crop":True,"independent_ffmpeg_lufs_and_true_peak":ind}
    assert c("get_project")==saved
    before={p:p.read_bytes() for p in [stereo,mono]}
    # Each source channel is legal PCM but their reference sum overloads.
    g=program("overload",6,lambda i:[.75,.75,.75,0.,.75,.75] if i==3000 else [0.]*6)
    c("set_surround_mix",graph=g)
    high=d/"loud-master.wav";c("export_surround_master",path=str(high));h=decode(high)
    for layout,path in [("stereo",stereo),("mono",mono)]:
        refused(lambda:c("export_surround_fold_down",path=str(path),layout=layout,overwrite=True),"fold-down exceeds full scale")
        assert path.read_bytes()==before[path]
        q=c("export_surround_fold_down",path=str(path),layout=layout,overwrite=True,output_gain_db=-12)
        expected=oracle(h,layout,-12)
        inspect_wav(path,layout,expected)
        assert q["pcm24_sha256"]==hashlib.sha256(expected).hexdigest()
    # An authored LFE-only track is truly silent in both compatibility outputs.
    g=program("lfe",6,lambda i:[0.,0.,0.,.875,0.,0.] if i%97==0 else [0.]*6)
    c("set_surround_mix",graph=g)
    for layout,path in [("stereo",stereo),("mono",mono)]:
        q=c("export_surround_fold_down",path=str(path),layout=layout,overwrite=True,delivery={"mode":"verify","max_true_peak_dbtp":-24})
        assert q["delivery"]["target_met"] and q["delivery"]["measurements"]["integrated_lufs"] is None
        assert q["delivery"]["measurements"]["true_peak_dbtp"] is None
        inspect_wav(path,layout,bytes(TICK(6)*3*len(ROWS[layout])))
    assert not list(d.glob(".kimo-render-*"))
    print("PASS native compatibility fold-down, exact output sample hashes, matrix/phase/LFE, odd PCM24 padding, independent FFmpeg meters, preserved prior masters, explicit gain/verify: "+json.dumps(results))

if __name__=="__main__":
    with tempfile.TemporaryDirectory(prefix="kimo-fold-down-") as t:
        d=Path(t)
        if "--oracle-only" in sys.argv:oracle_only(d)
        else:
            root=Path(__file__).resolve().parents[1]
            exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
            with Kimo(str(exe),timeout=180) as k:proof(k,d)

"""Actual native surround rate conform, including rational clock and PTS gaps."""
import array,cmath,json,math,os,struct,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused
from surround_stems_stdio import unpack

BASE=1<<23

def wave(path,rate,raw):
    guid=bytes.fromhex("0100000000001000800000aa00389b71")
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,6,rate,rate*18,18,24,22,24,0x60f,guid)
    path.write_bytes(b"RIFF"+struct.pack("<I",60+len(raw))+b"WAVEfmt "+
                     struct.pack("<I",40)+fmt+b"data"+struct.pack("<I",len(raw))+raw)

def fixture(rate):
    # Frequencies intentionally straddle the conversion's pass/stop bands.
    freqs=[1000,10000,14000,80] if rate==32000 else [1000,19000,26000 if rate>=88200 else 20000,80]
    raw=bytearray(rate*18)
    for i in range(rate):
        values=[.1*math.sin(math.tau*f*i/rate) for f in freqs]+[.5 if i==rate//2 else 0.,.0625]
        for ch,v in enumerate(values):
            p=18*i+3*ch;raw[p:p+3]=round(v*BASE).to_bytes(3,"little",signed=True)
    return raw

def amp(x,ch,f):
    # Inner half-second integer-period DFT coefficient, outside boundaries.
    z=sum(cmath.exp(complex(0,math.tau*f*i/48000))*x[i*6+ch] for i in range(12000,36000))
    return abs(z)*2/24000

def as_f32(data):
    x=array.array("f");x.frombytes(data)
    if os.sys.byteorder!="little":x.byteswap()
    return x

def proof(k,d):
    c=k.call
    def graph(path,duration=1,in_point=0):
        c("new_project",width=64,height=64,fps=24)
        a=c("import_media",path=str(path))["asset_id"]
        t=c("add_audio_clip",asset_id=a,start=0,duration=duration,in_point=in_point)["track_id"]
        c("set_surround_mix",graph={"routes":[{"track_id":t,"source":"native_5_1"}]})
    def tap(name,**kw):
        target=d/(name+".tar")
        r=c("export_surround_stems",path=str(target),master_input=True,include_master=False,**kw)
        m,data=unpack(target,d)
        assert r["manifest"]==m
        return m,data["master-input.wav"]
    evidence=[];full96=None;src96=None;raw96=None;src192=None;raw192=None
    for rate in (32000,44100,88200,96000,192000):
        p=d/f"native-{rate}.wav";raw=fixture(rate);wave(p,rate,raw)
        graph(p)
        m,full=tap(f"full-{rate}")
        assert len(full)==48000*24
        conf=m["native_rate_conform"]
        assert conf["source_rates"]==[rate] and conf["target_rate"]==48000 and conf["exact_rational"]
        x=as_f32(full)
        f=10000 if rate==32000 else 19000
        pass_db=20*math.log10(amp(x,1,f)/.1)
        assert abs(pass_db)<.001,(rate,pass_db)
        if rate>=88200 or rate==32000:
            # 26k downsample alias to 22k; for 32k upsample the 10k
            # source image lands at 32k-10k=22k. Both must be rejected.
            channel=1 if rate==32000 else 2
            alias_db=20*math.log10(max(1e-30,amp(x,channel,22000)/.1))
            assert alias_db < -95,(rate,alias_db)
        else:alias_db=None
        impulse=max(range(22000,26000),key=lambda i:abs(x[6*i+4]))
        assert impulse==24000,(rate,impulse)
        assert abs(x[23000*6+5]-.0625)<2e-6
        cm,crop=tap(f"crop-{rate}",start_frame=6,end_frame=18)
        assert cm["start_sample"]==12000 and crop==full[12000*24:36000*24]
        evidence.append({"source_rate":rate,"passband_gain_error_db":pass_db,"alias_or_image_db":alias_db,"impulse_sample":impulse})
        if rate==96000:full96=full;src96=p;raw96=raw
        if rate==192000:src192=p;raw192=raw
    # Absolute 48k source trim after SRC, not a separately primed filter.
    graph(src96,duration=.5,in_point=37/48000)
    _,trim=tap("source-trim")
    assert trim==full96[37*24:(24000+37)*24]
    # A REAL native-rate timestamp hole (plus one-sample discontinuity) is
    # equivalent to manually inserting silence at the native sample grid.
    gapped=d/"gap96.nut"
    subprocess.run(["ffmpeg","-v","error","-i",str(src96),"-af",
                    "asetnsamples=n=1200,asetpts=PTS+gte(T\\,0.25)*24000+gte(T\\,0.5)",
                    "-c:a","flac","-frame_size","1200",str(gapped)],check=True)
    ref=d/"gap96-reference.wav"
    wave(ref,96000,raw96[:24000*18]+bytes(24000*18)+raw96[24000*18:48000*18]+bytes(18)+raw96[48000*18:])
    graph(gapped,duration=1.25);_,gap=tap("actual-gap")
    graph(ref,duration=1.25);_,manual=tap("manual-gap")
    assert len(gap)==60000*24 and gap==manual
    # Delayed audio relative to a video stream must still originate at
    # media time zero before the native-rate SRC.
    delayed=d/"delayed96.mov"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","color=black:s=32x32:r=25:d=2",
        "-itsoffset","0.125","-i",str(src96),"-map","0:v","-map","1:a","-c:v","mpeg4","-c:a","pcm_s24le",str(delayed)],check=True)
    delay_ref=d/"delay96-reference.wav";wave(delay_ref,96000,bytes(12000*18)+raw96)
    graph(delayed,duration=1.125);_,a=tap("real-delayed")
    graph(delay_ref,duration=1.125);_,b=tap("manual-delayed")
    assert len(a)==54000*24 and a==b
    # At 192 kHz a native sample is 5.2 microseconds: a fixed 10-us
    # timestamp threshold silently drops this timing correction. Validate
    # the quarter-native-period tolerance against an independent manual
    # insertion, including the fractional target-rate phase after the gap.
    one=d/"gap192.nut"
    subprocess.run(["ffmpeg","-v","error","-i",str(src192),"-af",
                    "asetnsamples=n=1200,asetpts=PTS+gte(T\\,0.5)",
                    "-c:a","flac","-frame_size","1200",str(one)],check=True)
    r192=d/"gap192-reference.wav"
    wave(r192,192000,raw192[:96000*18]+bytes(18)+raw192[96000*18:])
    graph(one);_,actual=tap("actual-gap192")
    graph(r192);_,expected=tap("manual-gap192")
    assert actual==expected
    # Unsupported irregular ratio must not quietly use an approximated
    # polyphase grid or replace a previous successful delivery.
    odd=d/"nonstandard.wav";wave(odd,47999,fixture(47999))
    graph(odd,duration=.5)
    old=d/"manual-gap.tar";prior=old.read_bytes()
    refused(lambda:c("export_surround_stems",path=str(old),master_input=True,include_master=False,overwrite=True),
            "supported native sample rate")
    assert old.read_bytes()==prior
    print(json.dumps({"native_src":evidence,"all_crops_exact":True,"source_trim_exact":True,"native_gap_pcm_equal":True,"single_192k_sample_gap_pcm_equal":True,"delayed_native_mov_pcm_equal":True,"unsupported_rate_preserves_old_package":True}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-native-src-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

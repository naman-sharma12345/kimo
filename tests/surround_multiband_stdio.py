"""Native complementary multiband crossover, per-band linked dynamics, exact crop."""
import copy,json,math,os,struct,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused
from surround_native_src_stdio import wave
from surround_stems_stdio import unpack,f32
from surround_convolution_stdio import floats

RATE=48000
BASE=1<<23
N=38400
FREQS=(200,1500,8000)

def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    src=d/"native-test-signals.wav";raw=bytearray();reference=[]
    for i in range(N):
        t=math.tau*i/RATE
        x=sum(a*math.sin(f*t) for f,a in zip(FREQS,(.08,.36,.07)))
        v=2*round(x*BASE/2)
        frame=[v,-v//2,BASE//8,-BASE//4,0,BASE//16]
        reference.extend(x/BASE for x in frame)
        raw.extend(b"".join(x.to_bytes(3,"little",signed=True) for x in frame))
    wave(src,RATE,raw)
    aid=c("import_media",path=str(src))["asset_id"]
    track=c("add_audio_clip",asset_id=aid,start=0,duration=N/RATE)["track_id"]
    insert={"kind":"multiband","crossovers_hz":[600,4000],"taps":4097,
            "speakers":["FL","FR"],"bands":[{},{},{}]}
    graph={"routes":[{"track_id":track,"source":"native_5_1","bus":"multiband"}],
           "buses":[{"id":"multiband","stage":{"inserts":[insert]}}]}
    def tap(name,**kw):
        path=d/(name+".tar")
        c("export_surround_stems",path=str(path),buses=["multiband"],master_input=True,include_master=False,**kw)
        m,data=unpack(path,d)
        assert data["stem-01.wav"]==data["master-input.wav"]
        return path,data["stem-01.wav"]
    # Exact bypass at all neutral bands, including uninterested channels.
    c("set_surround_mix",graph=graph);_,dry=tap("neutral")
    assert dry==b"".join(struct.pack("<f",v) for v in reference)
    # Print each isolated band via explicit mutes, and independently sum
    # the selected channels. Other speakers must remain bit-identical in
    # each print, not be multiplied by a detector or band mute.
    split=[]
    for b in range(3):
        iso=copy.deepcopy(graph)
        iso["buses"][0]["stage"]["inserts"][0]["bands"]=[{"mute":j!=b} for j in range(3)]
        c("set_surround_mix",graph=iso);_,y=tap(f"band-{b}")
        split.append(floats(y))
        for i in range(N):
            assert y[i*24+8:i*24+24]==dry[i*24+8:i*24+24]
    reconstruction=max(abs(sum(x[i] for x in split)-reference[i])
                       for i in range(N*6) if i%6<2)
    assert reconstruction<1.2e-7,reconstruction
    def tone(x,f):
        start,end=9600,28800
        a=sum(float(x[6*i])*math.sin(math.tau*f*i/RATE) for i in range(start,end))*2/(end-start)
        b=sum(float(x[6*i])*math.cos(math.tau*f*i/RATE) for i in range(start,end))*2/(end-start)
        return math.hypot(a,b)
    leak_db=[]
    for b,signal in enumerate(split):
        for j,f in enumerate(FREQS):
            ratio=tone(signal,f)/tone(reference,f)
            db=20*math.log10(max(ratio,1e-15))
            if b==j:assert abs(db)<.001,(b,j,db)
            else:assert db<-70,(b,j,db);leak_db.append(db)

    # Actual linked per-band peak detector with two milliseconds of
    # lookahead, instantaneous attack/release, known hard-knee ratio.
    # The independent model uses the three already printed band signals,
    # directly calculates each future peak and sums after a high-band trim.
    compressor={"threshold_db":-24.,"ratio":4.,"knee_db":0.,"attack_ms":0.,"release_ms":0.,
                "lookahead_ms":2.,"detector":"peak","detector_speakers":["FL"]}
    insert["bands"]=[{},{"compressor":compressor},{"gain_db":-3.}]
    c("set_surround_mix",graph=graph);snapshot=c("inspect_surround_mix")
    full,out=tap("dynamic");y=floats(out)
    error=0.
    for i in range(N):
        peak=max(abs(split[1][6*j]) for j in range(i,min(N,i+97)))
        reduction=max(0.,20*math.log10(peak)+24.)*.75 if peak else 0.
        g=10**(-reduction/20.)
        for ch in range(2):
            j=6*i+ch
            expected=f32(split[0][j]+f32(split[1][j]*g)+split[2][j]*10**(-3./20.))
            error=max(error,abs(y[j]-expected))
        assert out[i*24+8:i*24+24]==dry[i*24+8:i*24+24]
        assert abs(y[6*i+1]+.5*y[6*i])<1e-6
    assert error<1.2e-7,error
    _,crop=tap("crop",start_frame=4,end_frame=16)
    assert crop==out[4*1920*24:16*1920*24]
    save=d/"multiband.kimo";c("save_project",path=str(save))
    p=json.loads(save.read_text());assert p["kimo"]["schema_version"]==13
    p["kimo"]["schema_version"]=12;old=d/"older-reader.kimo";old.write_text(json.dumps(p))
    refused(lambda:c("load_project",path=str(old)),"schema_version 13")
    assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=25);c("load_project",path=str(save))
    _,reload=tap("reload");assert reload==out
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["crossovers_hz"]=[600,610]
    refused(lambda:c("set_surround_mix",graph=bad),"separated")
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["bands"][1]["compressor"]["key_bus"]="multiband"
    refused(lambda:c("set_surround_mix",graph=bad),"internal band detector")
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["bands"][1]["compressor"]["detector_speakers"]=["LFE"]
    refused(lambda:c("set_surround_mix",graph=bad),"subset")
    assert c("inspect_surround_mix")==snapshot and full.is_file()
    print(json.dumps({"neutral_bit_exact":True,"selected_reconstruction_max_abs_error":reconstruction,
                      "worst_far_stopband_leak_db":max(leak_db),"dynamic_scalar_max_abs_error":error,
                      "unselected_speakers_bit_exact":True,"exact_crop_and_reload":True,"minimum_schema":13}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-multiband-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

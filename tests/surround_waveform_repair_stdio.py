"""Manual two-sided native waveform restoration with actual PCM and known clean oracle."""
import array,copy,json,math,os,struct,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused
from surround_native_src_stdio import wave
from surround_stems_stdio import unpack
from surround_convolution_stdio import wave_float,floats

RATE=48000
BASE=1<<23
N=28800
REGIONS=[(6200,6221),(18200,18296)]

def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    clean=[];damaged=[];raw=bytearray()
    for i in range(N):
        # Independent deterministic nonmusical test oscillators.
        t=math.tau*i/RATE
        v=.12*math.sin(620*t)+.22*math.cos(1390*t+.4)+.04*math.sin(2790*t-.6)+.013
        # Quantization to even native PCM24 yields exact scaled FR.
        a=2*round(v*BASE/2)
        x=[a,-a//2,BASE//8,-BASE//16,0,BASE//4]
        clean.extend(a/BASE for a in x)
        if any(lo<=i<hi for lo,hi in REGIONS):
            x[0]=BASE*7//8 if i%2==0 else -BASE*3//4
            x[1]=-x[0]//2;x[2]=-BASE//4 # unselected, remains damaged
        damaged.extend(a/BASE for a in x)
        raw.extend(b"".join(a.to_bytes(3,"little",signed=True) for a in x))
    path=d/"damaged.wav";wave(path,RATE,raw)
    aid=c("import_media",path=str(path))["asset_id"]
    track=c("add_audio_clip",asset_id=aid,start=0,duration=N/RATE)["track_id"]
    repair={"kind":"waveform_repair","regions":[{"start_sample":a,"end_sample":b} for a,b in REGIONS],
            "context_samples":1024,"predictor_order":24,"speakers":["FL","FR"]}
    graph={"routes":[{"track_id":track,"source":"native_5_1","bus":"repaired"}],
           "buses":[{"id":"repaired","stage":{"inserts":[repair]}}]}
    def tap(name,**kw):
        path=d/(name+".tar")
        c("export_surround_stems",path=str(path),buses=["repaired"],master_input=True,include_master=False,**kw)
        _,data=unpack(path,d)
        assert data["stem-01.wav"]==data["master-input.wav"]
        return path,data["stem-01.wav"]
    c("set_surround_mix",graph=graph);snapshot=c("inspect_surround_mix")
    full,out=tap("repaired")
    y=floats(out);assert len(y)==N*6
    before=after=maximum=0.
    baseline=b"".join(struct.pack("<f",v) for v in damaged)
    for i in range(N):
        inside=any(lo<=i<hi for lo,hi in REGIONS)
        for ch in range(6):
            j=i*6+ch
            if not inside or ch>=2:
                assert out[j*4:(j+1)*4]==baseline[j*4:(j+1)*4]
            else:
                before+=(damaged[j]-clean[j])**2
                after+=(y[j]-clean[j])**2
                maximum=max(maximum,abs(y[j]-clean[j]))
        assert abs(y[i*6+1]+.5*y[i*6])<1e-6
    improvement=10*math.log10(before/after)
    assert improvement>40 and maximum<.02,(improvement,maximum)
    _,crop=tap("crop",start_frame=4,end_frame=12)
    assert crop==out[4*1920*24:12*1920*24]
    saved=d/"repair.kimo";c("save_project",path=str(saved))
    p=json.loads(saved.read_text());assert p["kimo"]["schema_version"]==12
    p["kimo"]["schema_version"]=11;old=d/"old-reader.kimo";old.write_text(json.dumps(p))
    refused(lambda:c("load_project",path=str(old)),"schema_version 12")
    assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=25);c("load_project",path=str(saved))
    _,reload=tap("reload");assert reload==out
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["regions"]=[
        {"start_sample":4000,"end_sample":4010},{"start_sample":4030,"end_sample":4040}]
    refused(lambda:c("set_surround_mix",graph=bad),"nonoverlapping")
    prior=full.read_bytes()
    bad=copy.deepcopy(graph);bad["buses"][0]["stage"]["inserts"][0]["regions"]=[
        {"start_sample":N-50,"end_sample":N-20}]
    c("set_surround_mix",graph=bad)
    refused(lambda:c("export_surround_stems",path=str(full),buses=["repaired"],include_master=False,overwrite=True),"full clean context")
    assert full.read_bytes()==prior

    # Localized hard-clipped peak whose clean neighborhood contains a
    # known high-level float waveform: restore above unity, do not clamp.
    c("new_project",width=64,height=64,fps=25)
    center=12000
    original=[1.4*math.cos(math.tau*600*(i-center)/RATE) for i in range(N)]
    clipped=original.copy()
    for i in range(center-10,center+11):clipped[i]=max(-1.,min(1.,clipped[i]))
    file=d/"clipped-float.wav"
    wave_float(file,[clipped,[.25]*N,[0.]*N,[0.]*N,[0.]*N,[0.]*N])
    a=c("import_media",path=str(file))["asset_id"]
    t=c("add_audio_clip",asset_id=a,start=0,duration=N/RATE)["track_id"]
    graph={"routes":[{"track_id":t,"source":"native_5_1","bus":"repaired"}],
           "buses":[{"id":"repaired","stage":{"inserts":[{"kind":"waveform_repair","regions":[
               {"start_sample":center-10,"end_sample":center+11}],"speakers":["FL"]}]}}]}
    c("set_surround_mix",graph=graph);_,out2=tap("clipped-restored")
    peak=floats(out2)[center*6];assert peak>1.35 and abs(peak-1.4)<.005,peak
    print(json.dumps({"repair_error_reduction_db":improvement,"repair_max_abs_error":maximum,
                      "restored_float_peak":peak,"true_float_peak":1.4,"untouched_samples_bit_exact":True,
                      "exact_crop_and_reload":True,"invalid_context_keeps_previous_archive":True}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-waveform-repair-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

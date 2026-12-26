"""Actual learned noise-print restoration with phase-coherent float PCM proof."""
import array,copy,json,math,os,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused
from surround_native_src_stdio import wave
from surround_stems_stdio import unpack

RATE=48000
BASE=1<<23
N=96000

def samples(b):
    a=array.array("f");a.frombytes(b)
    if os.sys.byteorder!="little":a.byteswap()
    return a

def proof(k,d):
    c=k.call
    # Stationary synthetic noise plus an original test tone and one isolated
    # impulse. No recorded or generated music, and no speech recognition.
    rng=196151;raw=bytearray(N*18);clean=[]
    for i in range(N):
        rng=(rng*6364136223846793005+1)&((1<<64)-1)
        noise=((rng>>32)/4294967296*2.-1.)*.025
        v=.16*math.sin(math.tau*1000*i/RATE) if 30000<=i<72000 else .5 if i==84000 else 0.
        clean.append(v);x=v+noise
        for ch,y in enumerate([x,-.5*x,.25*x,.125*x,0.,-x]):
            at=18*i+3*ch;raw[at:at+3]=round(y*BASE).to_bytes(3,"little",signed=True)
    path=d/"stationary-noise.wav";wave(path,RATE,raw)
    c("new_project",width=64,height=64,fps=24)
    a=c("import_media",path=str(path))["asset_id"]
    t=c("add_audio_clip",asset_id=a,start=0,duration=2)["track_id"]
    restore={"kind":"noise_restore","noise_start_sample":0,"noise_end_sample":24000,
             "fft_size":2048,"strength":1.,"max_reduction_db":24.,"oversubtract_db":6.,"smoothing_ms":20.,
             "profile_speakers":["FL","FR"]}
    graph={"routes":[{"track_id":t,"source":"native_5_1","bus":"restored"}],
           "buses":[{"id":"restored","stage":{"inserts":[restore]}}]}
    def tap(name,**kw):
        p=d/(name+".tar")
        report=c("export_surround_stems",path=str(p),buses=["restored"],master_input=True,include_master=False,**kw)
        m,data=unpack(p,d);assert m==report["manifest"]
        assert data["stem-01.wav"]==data["master-input.wav"]
        return p,data["stem-01.wav"]
    dry=copy.deepcopy(graph);dry["buses"][0]["stage"]["inserts"][0]["strength"]=0.
    c("set_surround_mix",graph=dry);_,before=tap("dry")
    # Bypass is bit-exact even with the profile's FFT size and history.
    expect=array.array("f",(int.from_bytes(raw[i:i+3],"little",signed=True)/BASE for i in range(0,len(raw),3)))
    if os.sys.byteorder!="little":expect.byteswap()
    assert before==expect.tobytes()
    c("set_surround_mix",graph=graph);snapshot=c("inspect_surround_mix")
    full,after=tap("restored")
    x,y=samples(before),samples(after)
    assert len(x)==len(y)==N*6
    def rms(z,start,end,ref=False):
        return math.sqrt(sum((z[6*i]-(clean[i] if ref else 0.))**2 for i in range(start,end))/(end-start))
    noise_db=20*math.log10(rms(x,8000,20000)/rms(y,8000,20000))
    snr_gain=20*math.log10(rms(x,38000,63000,True)/rms(y,38000,63000,True))
    amp=2*sum(y[6*i]*math.sin(math.tau*1000*i/RATE) for i in range(38000,62000))/24000
    tone_db=20*math.log10(amp/.16)
    assert noise_db>10 and snr_gain>8 and abs(tone_db)<.5,(noise_db,snr_gain,tone_db)
    assert max(abs(y[6*i+1]+.5*y[6*i]) for i in range(N))<1e-6
    assert max(abs(y[6*i+3]-.125*y[6*i]) for i in range(N))<1e-6
    assert max(abs(y[6*i+5]+y[6*i]) for i in range(N))<1e-7
    assert max(range(83000,85000),key=lambda i:abs(y[6*i]))==84000
    # The selected noise-only learning region is outside this crop; render
    # must still use the full profile, absolute windows and smoothing state.
    _,cut=tap("restored-crop",start_frame=12,end_frame=39)
    assert cut==after[24000*24:78000*24]
    project=d/"restoration.kimo";c("save_project",path=str(project))
    saved=json.loads(project.read_text());assert saved["kimo"]["schema_version"]==9
    saved["kimo"]["schema_version"]=8;bad=d/"old-reader.kimo";bad.write_text(json.dumps(saved))
    refused(lambda:c("load_project",path=str(bad)),"schema_version")
    assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=24);c("load_project",path=str(project))
    assert c("inspect_surround_mix")==snapshot
    _,reloaded=tap("restored-reloaded");assert reloaded==after
    prior=full.read_bytes()
    outside=copy.deepcopy(graph)
    n=outside["buses"][0]["stage"]["inserts"][0];n["noise_start_sample"]=90000;n["noise_end_sample"]=114000
    c("set_surround_mix",graph=outside)
    refused(lambda:c("export_surround_stems",path=str(full),buses=["restored"],include_master=False,overwrite=True),"outside")
    assert full.read_bytes()==prior
    silent=copy.deepcopy(graph);silent["buses"][0]["stage"]["inserts"][0]["profile_speakers"]=["SL"]
    c("set_surround_mix",graph=silent)
    refused(lambda:c("export_surround_stems",path=str(full),buses=["restored"],include_master=False,overwrite=True),"silent")
    assert full.read_bytes()==prior
    print(json.dumps({"noise_reduction_db":noise_db,"residual_snr_improvement_db":snr_gain,
        "tone_gain_db":tone_db,"impulse_sample":84000,"exact_crop_and_reload":True,"prior_archive_preserved":True}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-noise-restore-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

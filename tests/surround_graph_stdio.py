"""Actual PCM24 print graph, persisted and validated through MCP.
No downloaded media; independent impulse oracle and FFmpeg decoder.
"""
import copy,json,math,os
from pathlib import Path
import subprocess,sys,tempfile
from surround_master_stdio import source,pcm,check_media,refused,Kimo

RATE=48000
BASE=2**23
N=12000
HALF=-20*math.log10(2)

def decode(p):
    return subprocess.check_output(["ffmpeg","-v","error","-i",str(p),"-map","0:a:0","-c:a","pcm_s24le","-f","s24le","-"])

def tracks(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=24)
    def make(label,ch,markers,volume=1.0):
        path=d/f"{label}.wav";source(path,ch,markers)
        a=c("import_media",path=str(path))["asset_id"]
        q=c("add_audio_clip",asset_id=a,start=0,duration=N/RATE)
        c("set_audio",clip_id=q["clip_id"],volume=volume)
        return q["track_id"]
    native=make("native",6,[(2000+100*i,i,BASE//8) for i in range(6)])
    # Above-fullscale stereo route MUST not pass a limiter before shared sum.
    t1=make("positive",2,[(4096,0,BASE*3//4)],2.0)
    t2=make("negative",2,[(4096,0,-BASE//2)],2.0)
    auto=make("auto",2,[(8000,1,BASE//2)])
    return native,t1,t2,auto

def proof(k,d):
    c=k.call
    native,t1,t2,auto=tracks(k,d)
    g={"routes":[{"source":"native_5_1","track_id":native},
                 {"source":"stereo_mix","track_id":t1,"bus":"dialogue"},
                 {"source":"stereo_mix","track_id":t2,"bus":"effects"},
                 {"source":"stereo_mix","track_id":auto,"map":[None,"SR"],"bus":"master",
                  "stage":{"gain":{"keys":[{"sample":4000,"db":0},{"sample":8000,"db":HALF}]}},
                  "sends":[{"bus":"ambience","gain":{"db":HALF}}]}],
       "buses":[{"id":"dialogue","stage":{"inserts":[{"kind":"fir","speaker":"FL","coeffs":[.25,.5,.25]}]}},
                {"id":"ambience"},
                {"id":"effects","bus":"dialogue"}]}
    c("set_surround_mix",graph=g)
    snapshot=c("inspect_surround_mix")
    assert snapshot["processing_order"].index("effects")<snapshot["processing_order"].index("dialogue")
    # .75*2 + (-.5*2) = exactly .5, then compensated centered FIR.
    # .5*0.5 direct + .5*0.5*0.5 send = .375 to SR at sample 8000.
    expected=pcm(N,6,[(2000+100*i,i,BASE//8) for i in range(6)]+[
        (4095,0,BASE//8),(4096,0,BASE//4),(4097,0,BASE//8),(8000,5,BASE*3//8)])
    f=d/"whole.wav";c("export_surround_master",path=str(f))
    check_media(f,expected,N)
    # Six-channel export API must not substitute its historical stereo upmix.
    alias=d/"alias.wav";c("export_audio_as",path=str(alias),channels=6);check_media(alias,expected,N)
    chunk=d/"chunk.wav";c("export_surround_master",path=str(chunk),start_frame=2,end_frame=5)
    check_media(chunk,expected[4000*18:10000*18],6000)
    project=d/"graph.kimo";c("save_project",path=str(project))
    saved=json.loads(project.read_text());assert saved["kimo"]["schema_version"]==4
    downgraded=d/"downgraded.kimo";saved["kimo"]["schema_version"]=3
    downgraded.write_text(json.dumps(saved))
    refused(lambda:c("load_project",path=str(downgraded)),"schema_version")
    assert c("inspect_surround_mix")==snapshot
    invalid=copy.deepcopy(g);invalid["buses"][0]["bus"]="effects"
    # Feedback, missing routes, odd/unsymmetric FIRs and bad sample key order
    # are rejected without altering the graph or a previously printed master.
    refused(lambda:c("set_surround_mix",graph=invalid),"cycle")
    assert c("inspect_surround_mix")==snapshot
    invalid=copy.deepcopy(g);invalid["buses"][0]["stage"]["inserts"][0]["coeffs"]=[1,.5]
    refused(lambda:c("set_surround_mix",graph=invalid),"symmetric")
    invalid=copy.deepcopy(g);invalid["routes"][0]["track_id"]="missing"
    refused(lambda:c("set_surround_mix",graph=invalid),"missing")
    c("set_surround_mix",graph=None);assert c("inspect_surround_mix")["graph"] is None
    c("undo");assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=24)
    c("load_project",path=str(project));assert c("inspect_surround_mix")==snapshot
    reload=d/"reload.wav";c("export_surround_master",path=str(reload));check_media(reload,expected,N)
    sentinel=f.read_bytes()
    # Loud graph without linked limiter is refused rather than per-route clip.
    bad=copy.deepcopy(g);bad["routes"][2]["stage"]={"mute":True};bad["buses"][0]["stage"]={}
    c("set_surround_mix",graph=bad)
    refused(lambda:c("export_surround_master",path=str(f),overwrite=True),"full scale")
    assert f.read_bytes()==sentinel
    # Limiter: two six-channel outputs share one scalar gain history, retaining
    # exact ratios and state at a non-block-aligned crop and future lookahead.
    c("new_project",width=64,height=64,fps=24)
    a=d/"linked.wav"
    marks=[(1000,0,BASE*3//4),(3999,1,BASE//8),(5999,1,BASE//8),
           (6010,0,BASE*3//4),(6010,1,BASE//4),(6020,1,BASE//8)]
    source(a,6,marks);asset=c("import_media",path=str(a))["asset_id"]
    q=c("add_audio_clip",asset_id=asset,start=0,duration=N/RATE)
    c("set_audio",clip_id=q["clip_id"],volume=2)
    c("set_surround_mix",graph={"routes":[{"track_id":q["track_id"],"source":"native_5_1"}],"limiter_ceiling_db":HALF})
    linked=d/"linked-full.wav";c("export_surround_master",path=str(linked))
    linked_bytes=decode(linked);assert len(linked_bytes)==N*18
    def read(i,ch):
        at=(i*6+ch)*3
        return int.from_bytes(linked_bytes[at:at+3],"little",signed=True)/BASE
    assert abs(read(6010,0)-.5)<2/BASE
    assert abs(read(6010,1)-1/6)<2/BASE
    # Independent scalar scan of the lookahead target/gain over the full bus.
    x=[[0.]*6 for _ in range(N)]
    for i,ch,v in marks:x[i][ch]=2*v/BASE
    gain=1.0;attack=1-math.exp(-3/240);release=math.exp(-1/(48000*.08))
    peaks=[max(abs(v) for v in f) for f in x]
    for i in range(N):
        hi=max(peaks[i:i+241])
        target=min(1,.5/hi) if hi>0 else 1.
        gain=gain+(target-gain)*attack if target<gain else target+(gain-target)*release
        maximum=max(abs(v) for v in x[i]);final=min(gain,.5/maximum) if maximum else gain
        for ch in range(6):assert abs(read(i,ch)-x[i][ch]*final)<2/BASE,(i,ch,read(i,ch),x[i][ch]*final)
    for start,end in [(1,3),(3,5)]:
        f2=d/f"linked-{start}.wav";c("export_surround_master",path=str(f2),start_frame=start,end_frame=end)
        assert decode(f2)==linked_bytes[start*2000*18:end*2000*18]
    print("PASS persistent 5.1 graph; six signals, overs + cancellation before master, compensated FIR, automated send, exact crop/reload, rejected feedback/FIR/missing route; common linked limiter scalar oracle and range state")

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/"kimo-mcp"))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-surround-graph-") as t,Kimo(str(exe),timeout=120) as k:proof(k,Path(t))

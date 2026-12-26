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

def dynamics_proof(k,d):
    """Persisted external post-fader key. Independent nonlinear PCM oracle."""
    c=k.call;c("new_project",width=64,height=64,fps=24)
    bed=[BASE//4,-BASE//8,BASE//16,BASE//2,-BASE//4,BASE//32]
    def key_sample(i):
        return BASE//2 if (1990<=i<3190 or 4900<=i<6500 or i==N-1) else 0
    def track(name,markers):
        path=d/(name+".wav");source(path,6,markers)
        aid=c("import_media",path=str(path))["asset_id"]
        return c("add_audio_clip",asset_id=aid,start=0,duration=N/RATE)["track_id"]
    bt=track("dynamics-bed",[(i,ch,v) for i in range(N) for ch,v in enumerate(bed)])
    kt=track("detector",[(i,2,key_sample(i)) for i in range(N) if key_sample(i)]+
                         [(i,3,BASE*3//4) for i in range(N)])
    comp={"kind":"compressor","key_bus":"voice","threshold_db":-20,"ratio":4,"knee_db":6,
          "attack_ms":3,"release_ms":30,"lookahead_ms":2.5,"detector":"rms","rms_ms":4,
          "detector_speakers":["FC"]}
    graph={"routes":[{"track_id":bt,"source":"native_5_1","bus":"bed"},
                     {"track_id":kt,"source":"native_5_1","bus":"voice"}],
           "buses":[{"id":"bed","stage":{"inserts":[comp]}},
                    {"id":"voice","detector_only":True,"stage":{"gain":{"db":HALF}}}]}
    c("set_surround_mix",graph=graph);snapshot=c("inspect_surround_mix")
    assert snapshot["processing_order"]==["voice","bed"]
    full=d/"dynamics-full.wav";c("export_surround_master",path=str(full))
    got=decode(full);assert len(got)==N*18
    # Recalculate every rectangular causal RMS window and brute-force future
    # reduction maximum. Key post-fader=.5, LFE key not selected or audible.
    kp=[(key_sample(i)/BASE*.5)**2 for i in range(N)]
    desired=[]
    for i in range(N):
        p=sum(kp[max(0,i+1-192):i+1])/192
        if p==0:desired.append(0.);continue
        x=10*math.log10(p)+20
        # independently calculate dB output characteristic then reduction
        if x<=-3:output=x
        elif x>=3:output=x/4
        else:output=x+(1/4-1)*(x+3)**2/12
        desired.append(x-output)
    state=0.
    for i in range(N):
        want=max(desired[i:i+121])
        a=math.exp(-1/(48*(3 if want>state else 30)))
        state=a*state+(1-a)*want
        gain=10**(-state/20)
        for ch in range(6):
            at=3*(i*6+ch);sample=int.from_bytes(got[at:at+3],"little",signed=True)
            assert abs(sample-bed[ch]*gain)<=1.5,(i,ch,sample,bed[ch]*gain)
    crop=d/"dynamics-crop.wav"
    c("export_surround_master",path=str(crop),start_frame=2,end_frame=5)
    assert decode(crop)==got[4000*18:10000*18]
    project=d/"dynamics.kimo";c("save_project",path=str(project))
    saved=json.loads(project.read_text());assert saved["kimo"]["schema_version"]==6
    saved["kimo"]["schema_version"]=5;bad=d/"dynamics-downgrade.kimo";bad.write_text(json.dumps(saved))
    refused(lambda:c("load_project",path=str(bad)),"schema_version")
    assert c("inspect_surround_mix")==snapshot
    c("new_project",width=64,height=64,fps=24);c("load_project",path=str(project))
    assert c("inspect_surround_mix")==snapshot
    reload=d/"dynamics-reload.wav";c("export_surround_master",path=str(reload));assert decode(reload)==got
    badgraph=copy.deepcopy(graph);badgraph["buses"][0]["bus"]="voice"
    refused(lambda:c("set_surround_mix",graph=badgraph),"cycle")
    badgraph=copy.deepcopy(graph);badgraph["buses"][0]["stage"]["inserts"][0]["key_bus"]="missing"
    refused(lambda:c("set_surround_mix",graph=badgraph),"unknown compressor")
    badgraph=copy.deepcopy(graph);badgraph["buses"][0]["stage"]["inserts"][0]["ratio"]=0
    refused(lambda:c("set_surround_mix",graph=badgraph),"ratio")
    assert c("inspect_surround_mix")==snapshot and full.read_bytes()[68:]==got
    # A graph can exist only in saved undo history. Reader schema must
    # still cover it, and crash-style restore must recover exact undo PCM.
    c("set_surround_mix",graph=None)
    history=d/"dynamics-history.kimo"
    c("save_project",path=str(history),with_history=True,history_steps=1)
    assert json.loads(history.read_text())["kimo"]["schema_version"]==6
    c("new_project",width=64,height=64,fps=24)
    c("load_project",path=str(history),with_history=True,restore=True)
    assert c("inspect_surround_mix")["graph"] is None
    c("undo");assert c("inspect_surround_mix")==snapshot
    undo_file=d/"dynamics-restored-history.wav"
    c("export_surround_master",path=str(undo_file));assert decode(undo_file)==got
    # Mute the key, not the compressed bed: six dry channels (no key leakage).
    dry=copy.deepcopy(graph);dry["buses"][1]["stage"]["mute"]=True
    c("set_surround_mix",graph=dry);dry_file=d/"dynamics-muted-key.wav"
    c("export_surround_master",path=str(dry_file))
    dry_frame=b"".join(v.to_bytes(3,"little",signed=True) for v in bed)
    assert decode(dry_file)==dry_frame*N
    print("PASS sidechain graph order, held RMS/soft knee/attack/release/compensated lookahead against scalar oracle; PCM24 six-channel balance, muted key, crop/reload and invalid dependency refusal")

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/"kimo-mcp"))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-surround-graph-") as t,Kimo(str(exe),timeout=120) as k:
        proof(k,Path(t));dynamics_proof(k,Path(t))

"""Actual waveform-aware native crossfade, source handles, stereo/native mixer proof."""
import array,copy,json,math,os,struct,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused
from surround_native_src_stdio import wave
from surround_stems_stdio import unpack
from surround_convolution_stdio import floats

RATE=48000
BASE=1<<23
CUT=19200
N=38400
BEFORE=480
AFTER=720

def native_source(path,sign=1):
    raw=bytearray()
    for i in range(RATE):
        # A deterministic nonmusical test oscillator with independently
        # scaled channels; same source spans across the original cut.
        v=round((.25+.1*math.sin(math.tau*711*i/RATE))*BASE)
        vals=[v,-v//2,BASE//8,BASE//16,-BASE//4,0]
        raw.extend(b"".join((sign*x).to_bytes(3,"little",signed=True) for x in vals))
    wave(path,RATE,raw)

def proof(k,d):
    c=k.call
    src=d/"native.wav";native_source(src)
    inverse=d/"inverted.wav";native_source(inverse,-1)
    def project(path=src,right_path=None,right_in=.4,native=True):
        c("new_project",width=64,height=64,fps=25)
        a=c("import_media",path=str(path))["asset_id"]
        b=a if right_path is None else c("import_media",path=str(right_path))["asset_id"]
        l=c("add_audio_clip",asset_id=a,start=0,duration=.4,in_point=0.)
        r=c("add_audio_clip",asset_id=b,track_id=l["track_id"],start=.4,duration=.4,in_point=right_in)
        if native:
            c("set_surround_mix",graph={"routes":[{"track_id":l["track_id"],"source":"native_5_1"}]})
        return l,r,{"left_clip_id":l["clip_id"],"right_clip_id":r["clip_id"],
                    "before_samples":BEFORE,"after_samples":AFTER}
    def tap(name,**kw):
        target=d/(name+".tar")
        c("export_surround_stems",path=str(target),master_input=True,include_master=False,**kw)
        _,data=unpack(target,d);return data["master-input.wav"]
    def clips():
        p=c("get_project")
        return {x["id"]:x for t in p["tracks"] for x in t["clips"]}
    def geometry(p):
        return {id:(x["start"],x["duration"],x["in_point"]) for id,x in p.items()}
    l,r,args=project()
    original=clips();base=tap("straight")
    plan=c("inspect_audio_crossfade",**args)
    assert clips()==original and plan["cut_sample"]==CUT
    assert plan["overlap_start_sample"]==CUT-BEFORE and plan["overlap_end_sample"]==CUT+AFTER
    assert plan["left_source_start_sample"]==plan["right_source_start_sample"]==CUT-BEFORE
    assert abs(plan["source_correlation"]-1)<1e-12 and plan["law"]["kind"]=="correlation_power"
    result=c("apply_audio_crossfade",**args);assert result["applied"] and not result["replacing_existing"]
    authored=clips();assert geometry(authored)==geometry(original)
    la=authored[l["clip_id"]]["audio"];ra=authored[r["clip_id"]]["audio"]
    assert round(la["tail"]*RATE)==AFTER and round(ra["lead"]*RATE)==BEFORE
    assert round(la["fade_out"]*RATE)==BEFORE+AFTER and la["fade_out_law"]==ra["fade_in_law"]
    # Legacy interchange cannot silently flatten typed overlap/law into
    # raw cuts. Refuse before overwriting any prior document.
    for tool,ext in [("export_timeline",".otio"),("export_timeline",".fcpxml"),
                     ("export_timeline",".xml"),("export_aaf",".aaf"),("export_aaf",".omf")]:
        existing=d/("prior-interchange"+ext)
        before=b"previous authored interchange";existing.write_bytes(before)
        refused(lambda:c(tool,path=str(existing),overwrite=True),"active typed audio crossfade")
        assert existing.read_bytes()==before
    full=tap("crossfade")
    error=max(abs(a-b) for a,b in zip(floats(base),floats(full)))
    assert error<1.2e-7,error
    assert full[:(CUT-BEFORE)*24]==base[:(CUT-BEFORE)*24]
    assert full[(CUT+AFTER)*24:]==base[(CUT+AFTER)*24:]
    crop=tap("crop",start_frame=8,end_frame=13)
    assert crop==full[8*1920*24:13*1920*24]
    c("undo");assert clips()==original
    c("redo");assert clips()==authored
    # A second authoring replaces the recognized pair, not blindly
    # accumulating split offsets or overriding unrelated edge fades.
    replaced=c("apply_audio_crossfade",**dict(args,before_samples=0,after_samples=960))
    assert replaced["replacing_existing"] and replaced["overlap_start_sample"]==CUT
    assert geometry(clips())==geometry(original)
    new=tap("replacement")
    assert max(abs(a-b) for a,b in zip(floats(base),floats(new)))<1.2e-7
    c("undo");assert clips()==authored
    save=d/"crossfade.kimo";c("save_project",path=str(save))
    saved=json.loads(save.read_text());assert saved["kimo"]["schema_version"]==14
    old=copy.deepcopy(saved);old["kimo"]["schema_version"]=13;bad=d/"old.kimo";bad.write_text(json.dumps(old))
    refused(lambda:c("load_project",path=str(bad)),"schema_version 14")
    assert clips()==authored
    c("new_project",width=64,height=64,fps=25);c("load_project",path=str(save))
    assert tap("reload")==full
    c("clear_audio_crossfade",left_clip_id=l["clip_id"],right_clip_id=r["clip_id"])
    assert clips()==original and tap("cleared")==base
    # Plain cut documents can be exported after clearing the transition,
    # but the native mix has no interchange representation. Report it
    # explicitly in both human notes and machine-readable losses.
    for tool,ext in [("export_timeline",".otio"),("export_aaf",".aaf")]:
        res=c(tool,path=str(d/("plain-cut"+ext)))
        assert any(x["kind"]=="authored_surround_mix" and x["omitted"] for x in res["audio_losses"])
        assert any("surround routing" in note for note in res["notes"])

    # Strong negative correlation is inspectable, but automatic authoring
    # refuses it. Explicit gain-law choice is possible, never silent boost.
    l,r,args=project(src,inverse)
    before=clips()
    bad=c("inspect_audio_crossfade",**args)
    assert bad["auto_refused"] and bad["law"] is None and bad["source_correlation"]<-.99999
    refused(lambda:c("apply_audio_crossfade",**args),"anti-correlated")
    assert clips()==before
    manual=c("apply_audio_crossfade",**dict(args,law="linear"))
    assert manual["law"]["kind"]=="linear" and manual["warnings"]

    # Insufficient actual source handle and conflicting same-track edits
    # are transactional, including an existing independently authored fade.
    l,r,args=project(right_in=0.)
    before=clips()
    refused(lambda:c("apply_audio_crossfade",**args),"insufficient handle")
    assert clips()==before
    l,r,args=project()
    c("set_audio",clip_id=l["clip_id"],fade_out=.01)
    before=clips();refused(lambda:c("apply_audio_crossfade",**args),"already have a different fade")
    assert clips()==before
    c("set_audio",clip_id=l["clip_id"],fade_out=0.)
    a=c("import_media",path=str(src))["asset_id"]
    c("add_audio_clip",asset_id=a,track_id=l["track_id"],start=.39,duration=.05)
    before=clips();refused(lambda:c("apply_audio_crossfade",**args),"third potential audio clip")
    assert clips()==before

    # Ordinary stereo render uses the same per-sample law, not a surround-
    # only simulation. A coherent constant signal cannot dip at the cut.
    stereo=d/"stereo.wav"
    source(stereo,2,[(i,ch,v) for i in range(RATE) for ch,v in [(0,BASE//4),(1,-BASE//8)]])
    l,r,args=project(stereo,native=False)
    def stereo_export(name):
        p=d/(name+".wav");c("export_audio",path=str(p))
        b=subprocess.check_output(["ffmpeg","-v","error","-i",str(p),"-f","s16le","-c:a","pcm_s16le","-"])
        vals=array.array("h");vals.frombytes(b)
        if os.sys.byteorder!="little":vals.byteswap()
        return vals
    straight=stereo_export("stereo-straight")
    c("apply_audio_crossfade",**args)
    xf=stereo_export("stereo-crossfade")
    assert len(straight)==len(xf)==N*2
    stereo_error=max(abs(a-b) for a,b in zip(straight,xf))
    assert stereo_error<=1,stereo_error
    print(json.dumps({"native_coherent_max_abs_error":error,"stereo_max_integer_pcm16_error":stereo_error,
        "exact_native_crop_reload_clear":True,"source_handle_refusal":True,"negative_correlation_refusal":True,
        "atomic_undo_redo_replacement":True,"exact_picture_geometry":True,"minimum_schema":14}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-audio-crossfade-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

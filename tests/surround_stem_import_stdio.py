"""Actual authored TAR export -> strict native audio asset/time-reference reimport."""
import copy,hashlib,io,json,os,struct,tarfile,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused
from surround_stems_stdio import unpack,data_chunks

RATE=48000
BASE=1<<23
ORIGIN=172800000
START=2*1920
END=6*1920
N=END-START

def rewrite(path,entries):
    with tarfile.open(path,"w",format=tarfile.GNU_FORMAT) as tf:
        for name,data in entries.items():
            h=tarfile.TarInfo(name);h.size=len(data)
            tf.addfile(h,io.BytesIO(data))
    # Python tarfile pads to 10KiB records. Kimo v1 emits exactly two
    # final 512-byte zero blocks. Retain that same strict canonical layout
    # for malicious/forged fixture tests (not extra trailing padding).
    expected=sum(512+((len(data)+511)//512)*512 for data in entries.values())+1024
    with path.open("r+b") as f:f.truncate(expected)

def proof(k,d,store):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    src=d/"native.wav"
    marks=[(START+5,0,BASE*3//4),(START+111,2,BASE//4),(END-2,5,-BASE//2)]
    source(src,6,marks)
    a=c("import_media",path=str(src))["asset_id"]
    t=c("add_audio_clip",asset_id=a,start=0,duration=.5,volume=2)["track_id"]
    graph={"routes":[{"track_id":t,"source":"native_5_1","bus":"bed"}],
           "buses":[{"id":"bed"}],"master":{"gain":{"db":-6.020599913279624}}}
    c("set_surround_mix",graph=graph)
    package=d/"package.tar"
    c("export_surround_stems",path=str(package),buses=["bed"],master_input=True,start_frame=2,end_frame=6,
      timeline_origin_samples=str(ORIGIN))
    m,original=unpack(package,d)
    assert m["sample_frames"]==N and m["time_reference_samples"]==ORIGIN+START
    assert struct.unpack_from("<f",original["stem-01.wav"],5*24)[0]==1.5
    inspected=c("inspect_surround_stems",path=str(package))
    assert inspected["time_reference_samples"]==ORIGIN+START and inspected["source_start_sample"]==START
    assert inspected["original_project_origin_samples"]==ORIGIN and not inspected["payload_validated"]
    assert {x["file"] for x in inspected["members"]}=={"stem-01.wav","master-input.wav","master.wav"}
    with tarfile.open(package,"r:") as tf:
        members={x.name:tf.extractfile(x).read() for x in tf.getmembers()}

    # A fresh programme with a picture-length marker; default import creates
    # two separate MUTED audio tracks, no accidental key/reference double sum.
    c("new_project",width=64,height=64,fps=25)
    p=c("add_track")["track_id"]
    c("add_clip",track_id=p,source_type="solid",start=0,duration=.6,color=[.2,.2,.2])
    baseline=c("get_project")
    result=c("import_surround_stems",path=str(package),members=["master.wav","stem-01.wav"])
    assert result["timeline_start_sample"]==START and result["timeline_end_sample"]==END
    assert result["selected_payloads_validated"] and result["placed_on_muted_tracks"]
    assert c("inspect_surround_mix")["graph"] is None
    project=c("get_project")
    tracks={x["id"]:x for x in project["tracks"]}
    by={x["file"]:x for x in result["imported"]}
    for name,item in by.items():
        file=Path(item["path"]);assert file.read_bytes()==members[name]
        assert hashlib.sha256(file.read_bytes()).hexdigest()==item["sha256"]
        assert tracks[item["track_id"]]["muted"]
        clip=tracks[item["track_id"]]["clips"][0]
        assert round(clip["start"]*RATE)==START and round(clip["duration"]*RATE)==N
        assert clip["props"]["audio_only"]["base"]==1
        assert project["assets"][item["asset_id"]]["path"]==str(file)
    # Entire import is one undo step; media remains for redo.
    c("undo");u=c("get_project")
    assert len(u["tracks"])==len(baseline["tracks"]) and u["assets"]==baseline["assets"]
    c("redo");r=c("get_project");assert r["assets"]==project["assets"]
    assert all(Path(x["path"]).is_file() for x in by.values())

    # Unmute ONLY the desired float tap and author its native route.
    # Its >unity sample retains exact original program address on reprint.
    stem=by["stem-01.wav"];c("set_track",track_id=stem["track_id"],muted=False)
    c("set_surround_mix",graph={"routes":[stem["suggested_native_route"]]})
    reprinted=d/"reprinted.tar";c("export_surround_stems",path=str(reprinted),master_input=True,include_master=False)
    rm,rdata=unpack(reprinted,d)
    expected=bytes(START*24)+original["stem-01.wav"]+bytes((rm["sample_frames"]-END)*24)
    assert rdata["master-input.wav"]==expected
    # Ordinary project JSON persists imported asset paths and no new shape.
    saved=d/"reimported.kimo";c("save_project",path=str(saved));c("new_project",width=64,height=64,fps=25)
    c("load_project",path=str(saved));reload=d/"reloaded.tar"
    c("export_surround_stems",path=str(reload),master_input=True,include_master=False)
    _,reload_data=unpack(reload,d);assert reload_data["master-input.wav"]==expected

    # The actual BWF reference, not a rounded frame number, is authoritative
    # when placing into a project with a changed timeline origin.
    c("new_project",width=64,height=64,fps=30000/1001)
    moved=c("import_surround_stems",path=str(package),members=["stem-01.wav"],project_origin_samples=str(ORIGIN+1920))
    assert moved["timeline_start_sample"]==START-1920
    p2=c("get_project");clip=p2["tracks"][0]["clips"][0]
    assert round(clip["start"]*RATE)==START-1920 and round(clip["duration"]*RATE)==N
    # Assets-only option never creates timeline tracks.
    assets=c("import_surround_stems",path=str(package),members=["master.wav"],place_tracks=False)
    assert not assets["placed_on_muted_tracks"] and len(c("get_project")["tracks"])==1

    # Every failure must preserve project and bundle inventory. In particular,
    # payload NaN in the SECOND selected stem cannot retain the first file.
    before=c("get_project");root=store/"surround-stems"
    bundles=set(root.iterdir())
    def failed(path,phrase,**opts):
        refused(lambda:c("import_surround_stems",path=str(path),members=["master.wav","stem-01.wav"],**opts),phrase)
        assert c("get_project")==before
        assert set(root.iterdir())==bundles
    failed(package,"max_import_bytes",max_import_bytes="1")
    failed(package,"before the destination",project_origin_samples=str(ORIGIN+START+1))
    malicious=copy.copy(members);malicious["../escaped.wav"]=b"x"
    bad=d/"traversal.tar";rewrite(bad,malicious);failed(bad,"disallowed")
    assert not (d/"escaped.wav").exists()
    forged=copy.copy(members);manifest=json.loads(forged["manifest.json"])
    manifest["time_reference_samples"]+=1
    for item in manifest["members"]:item["time_reference_samples"]+=1
    forged["manifest.json"]=json.dumps(manifest).encode();bad=d/"forged-clock.tar";rewrite(bad,forged)
    failed(bad,"header/BWF clock differs")
    nonfinite=copy.copy(members);w=bytearray(nonfinite["stem-01.wav"])
    # locate data using chunk table, never a guessed PCM offset
    pos=12
    while w[pos:pos+4]!=b"data":
        length=struct.unpack_from("<I",w,pos+4)[0];pos+=8+length+(length%2)
    struct.pack_into("<f",w,pos+8,float("nan"));nonfinite["stem-01.wav"]=bytes(w)
    bad=d/"nonfinite.tar";rewrite(bad,nonfinite)
    assert not c("inspect_surround_stems",path=str(bad))["payload_validated"]
    failed(bad,"nonfinite float PCM")
    print(json.dumps({"original_reference":ORIGIN+START,"placement_sample":START,
        "reprint_exact_float_and_unclipped":True,"origin_override_sample":START-1920,
        "undo_redo_and_reload":True,"malicious_archive_and_forged_clock_refused":True,
        "nonfinite_selected_payload_full_rollback":True}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-stem-import-") as t:
        d=Path(t);store=d/"assets";os.environ["KIMO_ASSET_DIR"]=str(store)
        with Kimo(str(exe),timeout=240) as k:proof(k,d,store)

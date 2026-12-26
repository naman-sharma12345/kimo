"""Independent original-media pins remain binding on native nested probes and IR reads."""
import hashlib,json,os,struct,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source,refused
from surround_convolution_stdio import wave_float

BASE=1<<23

def proof(k,d):
    c=k.call
    c("new_project",width=64,height=64,fps=25)
    src=d/"pinned-nested.wav"
    source(src,6,[(2400,0,BASE//4)])
    original=src.read_bytes()
    aid=c("import_media",path=str(src))["asset_id"]
    leaf=c("add_audio_clip",asset_id=aid,start=0,duration=.4)
    c("pin_original_media",asset_ids=[aid])
    group=c("group_clips",clip_ids=[leaf["clip_id"]])["clip_id"]
    p=c("get_project")
    track=next(t["id"] for t in p["tracks"] if any(x["id"]==group for x in t["clips"]))
    c("set_surround_mix",graph={"routes":[{"track_id":track,"source":"native_5_1"}]})
    target=d/"prior.wav";prior=b"prior native master must remain unchanged";target.write_bytes(prior)
    # The original genuinely has audio; native route cannot consume a
    # stereo nested composition directly.
    refused(lambda:c("export_surround_master",path=str(target),overwrite=True),"nested audio")
    assert target.read_bytes()==prior
    silent=d/"silent.mov"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","color=black:s=32x32:r=25:d=0.4",
                    "-an","-c:v","mpeg4",str(silent)],check=True)
    src.write_bytes(silent.read_bytes())
    # Verify the actual decoy now probes as no audio, even under the
    # original WAV filename. Without the extra native preflight check this
    # classification would silently omit the original nested sound.
    probe=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","a:0","-show_streams","-of","json",str(src)]))
    assert not probe["streams"]
    refused(lambda:c("export_surround_master",path=str(target),overwrite=True),"content identity mismatch")
    assert target.read_bytes()==prior
    src.write_bytes(original)
    refused(lambda:c("export_surround_master",path=str(target),overwrite=True),"nested audio")
    assert target.read_bytes()==prior

    # IR-specific authored pins are additional restrictions, not permission
    # to consume an altered separately pinned original asset.
    c("new_project",width=64,height=64,fps=25)
    bed=d/"bed.wav";source(bed,6,[(100,0,BASE//8)])
    a=c("import_media",path=str(bed))["asset_id"]
    t=c("add_audio_clip",asset_id=a,start=0,duration=.4)["track_id"]
    ir=d/"pinned-ir.wav";wave_float(ir,[[0.75,0.,0.125]])
    original=ir.read_bytes();meta=ir.stat()
    iid=c("import_media",path=str(ir))["asset_id"]
    c("pin_original_media",asset_ids=[iid])
    info=c("inspect_surround_ir",asset_id=iid)
    graph={"routes":[{"track_id":t,"source":"native_5_1","stage":{"inserts":[info["insert"]]}}]}
    c("set_surround_mix",graph=graph);snapshot=c("get_project")
    # Same size and mtime, still valid mono float WAVE, different samples.
    wrong=bytearray(original);wrong[-4:]=struct.pack("<f",.25)
    ir.write_bytes(wrong);os.utime(ir,ns=(meta.st_atime_ns,meta.st_mtime_ns))
    refused(lambda:c("inspect_surround_ir",asset_id=iid),"content identity mismatch")
    changed=hashlib.sha256(wrong).hexdigest()
    # Even manually authoring the correct new IR hash cannot override the
    # independent original-media pin.
    graph["routes"][0]["stage"]["inserts"][0]["sha256"]=changed
    refused(lambda:c("set_surround_mix",graph=graph),"content identity mismatch")
    assert c("get_project")==snapshot
    c("unpin_original_media",asset_ids=[iid])
    assert c("inspect_surround_ir",asset_id=iid)["sha256"]==changed
    c("set_surround_mix",graph=graph)
    print(json.dumps({"changed_pinned_nested_without_audio_refused":True,
                      "prior_native_master_preserved":True,"changed_pinned_ir_inspect_and_reauthor_refused":True,
                      "explicit_unpin_allows_reauthor":True}))
if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-pinned-surround-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

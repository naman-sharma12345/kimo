"""Actual certified original seek vs canonical seek-off on CC0 stock.

Linux proof uses transparent exec wrappers to record actual ffprobe/FFmpeg
argv and establish candidate use, not timing-based inference. Native engine
still performs every decode itself. Both comparison runs select software.
A longer, explicitly tagged, repeated CC0 Mount Hood CFR review plate is
independently authored; loop boundaries are deliberate, not source claims.
"""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
from PIL import Image,ImageDraw
from verified_vfr_stock import Kimo,file_sha,raw

W,H,FPS=640,360,25
IN_FRAMES=3
POINTS=(1025,620,1050,450,980,1075)


def author(stock,out):
    subprocess.run(["ffmpeg","-v","error","-nostdin","-threads","1","-stream_loop","8","-i",str(stock),"-an",
        "-vf","fps=25,scale=640:360:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,setsar=1",
        "-t","48","-filter_threads","1","-c:v","libx264","-preset","veryfast","-crf","18","-g","50","-bf","3","-sc_threshold","0","-threads:v","1",
        "-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709:open-gop=0","-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-chroma_sample_location","left",
        "-enc_time_base","1:25","-video_track_timescale","25000","-fps_mode","passthrough","-f","mp4","-n",str(out)],check=True)


def wrappers(folder):
    folder.mkdir()
    for name in ("ffmpeg","ffprobe"):
        target=shutil.which(name);assert target
        p=folder/name
        p.write_text(f'''#!{sys.executable}\nimport os,sys,json,hashlib,pathlib\nargs=sys.argv[1:]\nrow={{"tool":{name!r},"args":args}}\nfor part in args:\n    q=pathlib.Path(part)\n    if q.name=="source.mp4" and q.parent.name.startswith("kimo-private-original-seek-"):\n        assert q.is_file() and not q.is_symlink()\n        row["private_snapshot"]={{"member":str(q),"bytes":q.stat().st_size,"sha256":hashlib.sha256(q.read_bytes()).hexdigest()}}\nwith open(os.environ["KIMO_SEEK_PROOF_TRACE"],"a",encoding="utf-8") as f:f.write(json.dumps(row)+"\\n")\nos.execv({target!r},[{target!r}]+args)\n''')
        p.chmod(0o755)


@contextlib.contextmanager
def environment(changes):
    old={k:os.environ.get(k) for k in changes}
    try:
        for k,v in changes.items():
            if v is None:os.environ.pop(k,None)
            else:os.environ[k]=v
        yield
    finally:
        for k,v in old.items():
            if v is None:os.environ.pop(k,None)
            else:os.environ[k]=v


def trace_rows(path):
    return [json.loads(l) for l in path.read_text().splitlines() if l]


def is_candidate(call):
    args=call["args"]
    return call["tool"]=="ffmpeg" and "-filter_complex" in args and any("trim=start_pts=" in arg and "[audit]" in arg for arg in args)


def is_canonical_prefix(call,source):
    args=call["args"]
    return call["tool"]=="ffmpeg" and str(source) in args and "-vf" in args and any("trim=start_frame=" in arg and "setpts=PTS/" in arg for arg in args)


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);source=out/"review-stock-cfr-avc.mp4";stock=a.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="3835d09b8ed499b1f808c39789da5be9c7990381"
    stock_sha=file_sha(stock);author(stock,source);source_sha=file_sha(source)
    probe=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-show_format","-of","json",str(source)]));p=probe["streams"][0]
    assert p["codec_name"]=="h264" and p["has_b_frames"]>0 and p["nb_frames"]=="1200" and p["sample_aspect_ratio"]=="1:1" and p["r_frame_rate"]=="25/1"
    engine=str(a.engine.resolve());shim=out/"trace-tools";wrappers(shim)
    rows={};project=out/"seek-review.kimo"
    for mode in ("certified","canonical"):
        log=out/f"{mode}-processes.jsonl";folder=out/mode;folder.mkdir()
        env={"PATH":str(shim)+os.pathsep+os.environ["PATH"],"KIMO_SEEK_PROOF_TRACE":str(log),"KIMO_DECODE_SEEK":"on" if mode=="certified" else "off","KIMO_HWACCEL":"off"}
        with environment(env),Kimo(engine) as k:
            if mode=="certified":
                k.call("new_project",width=W,height=H,fps=FPS,render_quality="legacy")
                aid=k.call("import_media",path=str(source))["asset_id"];track=k.call("add_track")["track_id"]
                k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=0,duration=46,in_point=IN_FRAMES/FPS)
                k.call("save_project",path=str(project))
            else:k.call("load_project",path=str(project))
            times=[];files=[];window_routes=[]
            for i,rf in enumerate(POINTS):
                before=len(trace_rows(log))
                dest=folder/f"record-{rf}.png";beg=time.perf_counter();result=k.call("render_frame",time=rf/FPS,path=str(dest),inline="never");elapsed=time.perf_counter()-beg
                assert result["proxy_assets"]==[];times.append(elapsed*1000);files.append(dest)
                calls=trace_rows(log)[before:];nc=sum(is_candidate(r) for r in calls);np=sum(is_canonical_prefix(r,source) for r in calls)
                # A candidate attempt followed by canonical prefix decode
                # is a fallback, NOT an accepted fast window. Trace each
                # actual request, rather than infer success from time.
                if mode=="certified":assert nc>=1 and np==0,(rf,nc,np,"certified candidate fell back")
                else:assert nc==0 and np>=1,(rf,nc,np,"canonical reference did not decode")
                window_routes.append({"record_frame":rf,"certified_attempts":nc,"canonical_prefix_decodes":np})
            final=folder/"final-deep";final.mkdir();k.call("export_alpha",format="png16",path=str(final/"f_%03d.png"),start=1090/FPS,end=1093/FPS)
            finals=sorted(final.glob("*.png"));assert len(finals)==3 and all(f.read_bytes()[24:26]==b"\x10\x06"for f in finals)
        trace=trace_rows(log);candidates=[r for r in trace if is_candidate(r)];packet_proofs=[r for r in trace if r["tool"]=="ffprobe" and "-show_packets" in r["args"]]
        if mode=="certified":
            assert candidates and packet_proofs,"native certified route never attempted"
            for row in candidates+packet_proofs:
                snap=row["private_snapshot"];member=Path(snap["member"])
                assert member!=source and snap["sha256"]==source_sha and snap["bytes"]==source.stat().st_size
                assert not member.exists() and not member.parent.exists(),"private snapshot not cleaned"
        else:assert not candidates
        rows[mode]={"milliseconds":times,"files":files,"finals":finals,"candidate_processes":len(candidates),"packet_inventory_probes":len(packet_proofs),"window_routes":window_routes}
    # Leaving the opt-in switch unset must be the ordinary canonical path,
    # not a measured slower implicit candidate.
    log=out/"default-processes.jsonl";default_png=out/"default-original.png"
    env={"PATH":str(shim)+os.pathsep+os.environ["PATH"],"KIMO_SEEK_PROOF_TRACE":str(log),"KIMO_DECODE_SEEK":None,"KIMO_HWACCEL":"off"}
    with environment(env),Kimo(engine) as k:
        k.call("load_project",path=str(project));k.call("render_frame",time=POINTS[0]/FPS,path=str(default_png),inline="never")
    calls=trace_rows(log);assert not any(is_candidate(r) for r in calls) and any(is_canonical_prefix(r,source) for r in calls)
    assert Image.open(default_png).convert("RGBA").tobytes()==Image.open(rows["canonical"]["files"][0]).convert("RGBA").tobytes()
    # Each native draft-free preview must match exact canonical project
    # pixels; an independent direct native source ordinal adds a separate
    # check that the legacy opaque identity clip did not select a neighbor.
    for rf,fast,slow in zip(POINTS,rows["certified"]["files"],rows["canonical"]["files"]):
        x=Image.open(fast).convert("RGBA").tobytes();y=Image.open(slow).convert("RGBA").tobytes();assert x==y==raw(source,IN_FRAMES+rf),(rf,"native source ordinal mismatch")
    assert [f.read_bytes()for f in rows["certified"]["finals"]]==[f.read_bytes()for f in rows["canonical"]["finals"]]
    assert file_sha(stock)==stock_sha and file_sha(source)==source_sha
    canvas=Image.new("RGB",(W*2,(H+34)*3),(20,24,30));draw=ImageDraw.Draw(canvas)
    for i,(rf,path) in enumerate(zip(POINTS,rows["certified"]["files"])):
        x,y=(i%2)*W,(i//2)*(H+34);canvas.paste(Image.open(path).convert("RGB"),(x,y));draw.text((x+8,y+H+4),f"record {rf} | exact native ordinal {rf+IN_FRAMES} | original preview",fill="white")
        draw.text((x+8,y+H+17),"certified and canonical complete RGBA match",fill="white")
    canvas.save(out/"certified-original-seek-stock-panel.png")
    report={"engine_sha256":file_sha(Path(engine)),"stock_sha256":stock_sha,"stock_derivative_sha256":source_sha,"source_size":source.stat().st_size,"record_frames":POINTS,
            "complete_native_rgba_bytes_compared":len(POINTS)*W*H*4,"complete_final_rgba16_pixels_compared":3*W*H,
            "stock_derivative":"explicit tagged CFR loop with closed GOP and B pictures; no new captured frames or calibration claim",
            "certified_candidate_processes":rows["certified"]["candidate_processes"],"certified_packet_inventory_probes":rows["certified"]["packet_inventory_probes"],
            "canonical_candidate_processes":rows["canonical"]["candidate_processes"],"default_route_canonical_and_exact":True,"all_certified_snapshot_full_hashes_match_and_cleaned":True,"per_request_routes":{"certified":rows["certified"]["window_routes"],"canonical":rows["canonical"]["window_routes"]},"actual_per_request_ms":{"certified":rows["certified"]["milliseconds"],"canonical":rows["canonical"]["milliseconds"]},
            "scope":"actual measured native engine CPU source-window correctness and observed local elapsed times, not universal hardware speed claim"}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))


if __name__=="__main__":main()

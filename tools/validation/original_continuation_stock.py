"""Actual exclusive original-decoder continuation on real-stock derivatives.

Linux transparent process traces distinguish actual continuation and ordinary
canonical windows. Independent one-pass FFmpeg source decode checks every
native review/delivery pixel against the established canonical clock, not just
against another continuation. Explicit VFR gaps are authored, not captured.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import threading
import time

from PIL import Image, ImageDraw
from certified_original_seek_stock import environment, trace_rows, wrappers


def calls(path):
    return trace_rows(path) if path.exists() else []
from verified_vfr_stock import Kimo, KimoError, file_sha

W, H = 192, 108
DELIVERY_FRAMES, REVIEW_FRAMES = 540, 96


def run(args):
    return subprocess.check_output(["ffmpeg", "-v", "error", "-nostdin", "-threads", "1"] + list(args))


def author(stock, source, vfr):
    vf = "fps=25,scale=192:108:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,setsar=1"
    if vfr:
        vf += ",select=not(eq(mod(n\\,9)\\,4))"
    run(["-stream_loop", "20", "-i", str(stock), "-an", "-vf", vf,
         "-t", "26", "-filter_threads", "1", "-c:v", "libx264", "-preset", "veryfast", "-crf", "18",
         "-g", "50", "-bf", "3", "-sc_threshold", "0", "-threads:v", "1", "-pix_fmt", "yuv420p",
         "-x264-params", "colorprim=bt709:transfer=bt709:colormatrix=bt709:open-gop=0",
         "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
         "-chroma_sample_location", "left", "-enc_time_base", "1:25", "-video_track_timescale", "25000",
         "-fps_mode", "passthrough", "-f", "mp4", "-n", str(source)])
    with source.open("ab") as f:
        f.write(b"\0\0\0\x0cfree1234")  # legal, visually inert atom for same-stat identity test
    h = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_streams", "-show_frames",
                                          "-show_entries", "stream=has_b_frames,sample_aspect_ratio,time_base,color_space:frame=best_effort_timestamp,pict_type",
                                          "-of", "json", str(source)]))
    pts = [f["best_effort_timestamp"] for f in h["frames"]]
    gaps = sorted(set(b-a for a,b in zip(pts, pts[1:])))
    assert gaps == ([1000,2000] if vfr else [1000]), gaps
    assert h["streams"][0]["time_base"] == "1/25000" and h["streams"][0]["has_b_frames"] > 0
    assert h["streams"][0]["sample_aspect_ratio"] == "1:1" and h["streams"][0]["color_space"] == "bt709"
    return {"original_frames": len(pts), "native_pts_gaps": gaps, "time_base": "1/25000"}


def canonical_oracle(source, fps, offset):
    # Direct sequential one-pass native source oracle, independent of the
    # Kimo Cache, producer, per-window decode and PNG/BMP paths.
    result = run(["-ss", str(offset), "-i", str(source), "-an", "-vf", f"setpts=PTS/1,fps={fps},format=rgba",
                  "-filter_threads", "1", "-frames:v", str(DELIVERY_FRAMES), "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
    assert len(result) == DELIVERY_FRAMES*W*H*4
    return result


def route(row, source):
    args = row["args"]
    if row["tool"] != "ffmpeg" or "-vf" not in args:
        return None
    vf = args[args.index("-vf")+1]
    if "trim=start_frame=" not in vf or "setpts=PTS/1" not in vf:
        return None
    if "private_snapshot" in row:
        return "private_replay" if ":end_frame=" in vf else "continuation"
    if str(source) in args:
        return "canonical"
    return None


def routes(trace, source, source_sha):
    counts = {"continuation":0,"private_replay":0,"canonical":0}
    windows=[]
    for row in trace:
        r=route(row, source)
        if not r:
            continue
        counts[r]+=1
        if r != "canonical":
            s=row["private_snapshot"]
            assert s["sha256"]==source_sha and s["bytes"]==source.stat().st_size
            assert not Path(s["member"]).parent.exists(), "leased private source was not cleaned"
        args=row["args"]; vf=args[args.index("-vf")+1]; span=vf.split("trim=start_frame=",1)[1].split(",",1)[0]
        windows.append({"type":r,"window":span,"frames":int(args[args.index("-frames:v")+1]) if "-frames:v" in args else None})
    return {"counts":counts,"windows":windows}


def review(k, folder, fps, oracle):
    """Review every record frame through actual async originals ring.

    Rate 1.001 gives stride 1 while deliberately bypassing adaptive skip
    and scheduling no audio. No calling-thread scrub fallback is allowed.
    """
    folder.mkdir()
    start=time.perf_counter()
    r=k.call("preview_stream",op="start",dir=str(folder),time=0,scale=1,media_mode="originals",playing=True,rate=1.001)
    current=0; seen={}; captures={}; deadline=time.monotonic()+120
    try:
        while current < REVIEW_FRAMES:
            assert time.monotonic()<deadline, (current,r)
            assert r["media_mode"]=="originals" and r["error"] is None and r["proxies"]==[] and r["run"]["stride"]==1,r
            for fo in r["frames"]:
                i=fo["index"]
                if i<current or i>=REVIEW_FRAMES or i in seen: continue
                p=folder/fo["name"]
                try: b=p.read_bytes()
                except FileNotFoundError: continue
                pixel=Image.open(__import__("io").BytesIO(b)).convert("RGBA").tobytes()
                want=oracle[i*W*H*4:(i+1)*W*H*4]
                assert pixel==want,(i,"independent source oracle mismatch in background ring")
                seen[i]=hashlib.sha256(pixel).hexdigest()
                if i in (0,47,95):captures[i]=pixel
            next_=current
            while next_ in seen:next_+=1
            if next_>current:
                current=next_
                if current<REVIEW_FRAMES:
                    r=k.call("preview_stream",op="update",time=current/fps,playing=True)
            else:
                time.sleep(.04);r=k.call("preview_stream",op="status")
    finally:
        k.call("preview_stream",op="stop")
    return time.perf_counter()-start, seen, captures


def png_delivery(k, folder, fps, oracle):
    folder.mkdir();beg=time.perf_counter();k.call("export_alpha",format="png",path=str(folder/"f_%04d.png"),start=0,end=DELIVERY_FRAMES/fps)
    elapsed=time.perf_counter()-beg;files=sorted(folder.glob("*.png"));assert len(files)==DELIVERY_FRAMES
    hashes=[]
    for i,p in enumerate(files):
        pixels=Image.open(p).convert("RGBA").tobytes();want=oracle[i*W*H*4:(i+1)*W*H*4]
        assert pixels==want,(i,"independent one-pass source clock/delivery mismatch")
        hashes.append(file_sha(p))
    return elapsed,hashes,files


def staged_refusal(engine, project, source, fps, env, log, dest):
    """Mutate a legal padding atom after real output begins, restore after refusal."""
    dest.write_bytes(b"last successfully published master")
    mt=source.stat().st_mtime_ns; size=source.stat().st_size; original=file_sha(source)
    done=threading.Event(); changed=threading.Event(); failure=[]
    def writer():
        try:
            limit=time.monotonic()+120
            while not done.is_set() and time.monotonic()<limit:
                # The independent trace establishes that the actual bound
                # continuation started; nontrivial stage bytes prove a
                # delivery has progressed beyond merely opening the encoder.
                if any(route(r,source)=="continuation" for r in calls(log)):
                    for p in dest.parent.glob(".kimo-render-*/"+dest.name):
                        try: ready=p.stat().st_size>65536
                        except FileNotFoundError:continue
                        if ready:
                            with source.open("r+b") as f:f.seek(-1,2);f.write(b"5")
                            os.utime(source,ns=(source.stat().st_atime_ns,mt));assert source.stat().st_size==size and file_sha(source)!=original
                            changed.set();return
                time.sleep(.015)
        except BaseException as e:failure.append(e)
    with environment(env), Kimo(engine) as k:
        k.call("load_project",path=str(project));t=threading.Thread(target=writer);t.start()
        try:
            try:k.call("export_alpha",format="prores4444",path=str(dest),start=0,end=DELIVERY_FRAMES/fps)
            except KimoError as e:refusal=str(e)
            else:raise AssertionError("delivery published after source content changed")
        finally:
            done.set();t.join()
            if file_sha(source)!=original:
                with source.open("r+b") as f:f.seek(-1,2);f.write(b"4")
                os.utime(source,ns=(source.stat().st_atime_ns,mt))
    assert not failure and changed.is_set(),failure
    assert "identity" in refusal or "original" in refusal,refusal
    assert dest.read_bytes()==b"last successfully published master" and file_sha(source)==original
    assert not list(dest.parent.glob(".kimo-render-*")), "failed delivery staging was not removed"
    return refusal


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);stock=a.stock.resolve();engine=str(a.engine.resolve())
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="3835d09b8ed499b1f808c39789da5be9c7990381"
    stock_sha=file_sha(stock);shim=out/"trace-tools";wrappers(shim)
    reports={};panels=[]
    for kind,fps,offset in [("CFR",25,.12),("VFR",24,.137)]:
        folder=out/kind;folder.mkdir();source=folder/"authored-stock.mp4";clock=author(stock,source,kind=="VFR");source_sha=file_sha(source);oracle=canonical_oracle(source,fps,offset);project=folder/"review.kimo";mode_data={}
        for mode in ("canonical","continuation"):
            dest=folder/mode;dest.mkdir();log=dest/"processes.jsonl"
            env={"PATH":str(shim)+os.pathsep+os.environ["PATH"],"KIMO_SEEK_PROOF_TRACE":str(log),"KIMO_ORIGINAL_CONTINUATION":"on" if mode=="continuation" else None,"KIMO_DECODE_SEEK":"off","KIMO_HWACCEL":"off","KIMO_DECODER":None}
            with environment(env),Kimo(engine) as k:
                if mode=="canonical":
                    k.call("new_project",width=W,height=H,fps=fps,render_quality="legacy")
                    aid=k.call("import_media",path=str(source))["asset_id"];track=k.call("add_track")["track_id"]
                    k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=0,duration=DELIVERY_FRAMES/fps,in_point=offset)
                    k.call("save_project",path=str(project))
                else:k.call("load_project",path=str(project))
                # Export AND live original review traverse multiple existing
                # cache opportunities. Don't conflate their process traces.
                before=len(calls(log));sec,hashes,files=png_delivery(k,dest/"png",fps,oracle);after=len(calls(log))
                elapsed_review,review_hashes,captures=review(k,dest/"ring",fps,oracle)
                # stop() cancels the actual background worker; wait for its
                # owned producer and private snapshot cleanup before exit.
                deadline=time.monotonic()+10
                while True:
                    leased=[Path(row["private_snapshot"]["member"]).parent for row in calls(log)[after:] if "private_snapshot" in row]
                    if not any(p.exists() for p in leased):break
                    assert time.monotonic()<deadline,"stop did not reap private original producer"
                    time.sleep(.05)
            trace=calls(log);delivery_routes=routes(trace[before:after],source,source_sha);review_routes=routes(trace[after:],source,source_sha)
            for r in (delivery_routes,review_routes):
                if mode=="canonical":assert r["counts"]["canonical"]>=2 and not r["counts"]["continuation"] and not r["counts"]["private_replay"],r
                else:assert r["counts"]["continuation"]>=1 and r["counts"]["canonical"]==0,r
            mode_data[mode]={"delivery_seconds":sec,"review_seconds":elapsed_review,"delivery_processes":delivery_routes,"review_processes":review_routes,"png_file_sha256":hashes,"review_pixel_sha256":review_hashes}
            if mode=="continuation":panels.extend((kind,i,files[i]) for i in (0,255,256,539))
        x,y=mode_data["canonical"],mode_data["continuation"]
        assert x["png_file_sha256"]==y["png_file_sha256"] and x["review_pixel_sha256"]==y["review_pixel_sha256"]
        for key in ("delivery_processes","review_processes"):
            assert sum(y[key]["counts"].values())<sum(x[key]["counts"].values()),(kind,key,x[key],y[key])
        # Reproducible mutation refusal on one bounded source profile only,
        # keeping the prior movie intact under actual late failure.
        if kind=="VFR":
            log=folder/"mutation-processes.jsonl";env["KIMO_SEEK_PROOF_TRACE"]=str(log)
            refusal=staged_refusal(engine,project,source,fps,env,log,folder/"prior-master.mov")
        assert file_sha(source)==source_sha
        reports[kind]={"clock":clock,"source_sha256":source_sha,"record_rate":fps,"source_in":offset,"modes":mode_data}
    assert file_sha(stock)==stock_sha
    canvas=Image.new("RGB",(W*4,(H+28)*2),(19,24,32));d=ImageDraw.Draw(canvas)
    for n,(kind,idx,png) in enumerate(panels):
        x,y=(n%4)*W,(n//4)*(H+28);canvas.paste(Image.open(png).convert("RGB"),(x,y));d.text((x+5,y+H+2),f"{kind} record {idx}",fill="white");d.text((x+5,y+H+14),"Native exact original",fill="white")
    canvas.save(out/"original-continuation-stock-panel.png")
    report={"engine_sha256":file_sha(Path(engine)),"stock_sha256":stock_sha,"native_delivery_rgba8_bytes":2*DELIVERY_FRAMES*W*H*4,"native_background_review_rgba8_bytes":2*REVIEW_FRAMES*W*H*4,"all_full_native_pixels_match_independent_sequential_clock_oracle":True,"all_png_file_hashes_and_review_pixel_hashes_match":True,"same_stat_mutation_refusal":refusal,"previous_master_unchanged":True,"profiles":reports,"scope":"Real-stock-derived software tagged-SDR original review and single-source PNG alpha delivery under explicit KIMO_ORIGINAL_CONTINUATION=on, ordinary route default; no universal speed or GPU claim."}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps({k:v for k,v in report.items() if k!="profiles"},indent=2))
    for kind,p in reports.items():
        for mode,m in p["modes"].items():print(kind,mode,{k:v for k,v in m.items() if "sha256" not in k})


if __name__=="__main__":main()

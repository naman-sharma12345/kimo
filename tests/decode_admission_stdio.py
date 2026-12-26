#!/usr/bin/env python3
"""Native Linux decoder-concurrency regression, actual FFmpeg and RGBA pixels.
Run from any cwd: python tests/decode_admission_stdio.py BINARY FRESH_DIR.
The wrapper extends the lifetime of real decode calls to make accidental overlap
measurable without huge frames or putting a real workstation at risk.
--baseline permits the known prior oversubscription, while reporting it.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
from unittest.mock import patch
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from mcp_client import Kimo, KimoError

W, H = 96, 64
def png(dst, index):
    def chunk(n, v):
        return struct.pack(">I", len(v))+n+v+struct.pack(">I", zlib.crc32(n+v))
    buf = b"".join(b"\0"+b"".join(bytes(((x*3+index*21)%256,(y*5+index*29)%256,
                            (x+y+index*31)%256, 255 if index == 0 else 44))
                         for x in range(W)) for y in range(H))
    dst.write_bytes(b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",W,H,8,6,0,0,0))
                    +chunk(b"IDAT",zlib.compress(buf))+chunk(b"IEND",b""))

WRAPPER = """
import os,subprocess,sys,time
argv=sys.argv[1:]
ff=os.environ["KIMO_ADMISSION_FFMPEG"]
source=next((argv[i+1] for i,a in enumerate(argv[:-1]) if a=="-i" and
             argv[i+1].startswith(os.environ["KIMO_ADMISSION_PLATES"]+os.sep)), None)
if source is None or "rawvideo" not in argv:
    os.execv(ff,[ff,*argv])
log=os.environ["KIMO_ADMISSION_TRACE"]
def record(kind):
    line=f"{kind} {os.getpid()} {os.path.basename(source)}\\n".encode()
    fd=os.open(log,os.O_WRONLY|os.O_APPEND|os.O_CREAT,0o600)
    try:os.write(fd,line)
    finally:os.close(fd)
record("begin")
try:
    time.sleep(.12)
    rc=subprocess.call([ff,*argv])
finally:record("end")
sys.exit(rc)
"""
def overlaps(trace):
    active=set(); distinct=set(); max_live=0; began=0
    for l in trace.read_text().splitlines():
        event,pid,source=l.split()
        if event=="begin":
            assert pid not in active,l
            active.add(pid); distinct.add(source); max_live=max(max_live,len(active));began+=1
        else:active.remove(pid)
    assert not active,active
    return {"peak_calls":max_live,"decode_calls":began,"distinct_sources":len(distinct)}

def pixels(ff, path):
    b=subprocess.check_output([ff,"-v","error","-i",str(path),"-frames:v","1",
              "-f","rawvideo","-pix_fmt","rgba","-"])
    assert len(b)==W*H*4 and len(set(b))>32
    return hashlib.sha256(b).hexdigest()

def run(binary, out, ff, plates, workers, trace):
    img=out/f"layers-{workers}.mp4"
    env={"PATH":str(out)+os.pathsep+os.environ["PATH"],"KIMO_ADMISSION_FFMPEG":ff,
         "KIMO_ADMISSION_PLATES":str(plates),"KIMO_ADMISSION_TRACE":str(trace),
         "KIMO_THREADS":str(workers),"KIMO_MEM_MB":"512","KIMO_SPECTATOR":"off",
         "KIMO_AUTO_PROXY":"off","KIMO_OBSERVE":"off"}
    with patch.dict(os.environ,env),Kimo(str(binary),timeout=45) as k:
        k.call("project_set",width=W,height=H,fps=24)
        for f in sorted(plates.glob("*.png")):
            aid=k.call("import_media",path=str(f))["asset_id"]
            tr=k.call("add_track")["track_id"]
            k.call("add_clip",track_id=tr,asset_id=aid,source_type="media",start=0,duration=.167)
        trace.write_text("")
        k.call("export",path=str(img),start=0,end=1/24,audio=False,low_memory=True,crf=0)
        # Calls return only after all decode jobs have joined.
        receipt=overlaps(trace)
        assert receipt["distinct_sources"]==len(list(plates.glob("*.png"))),receipt
        receipt["worker_cap"]=workers
        receipt["pixels_sha256"]=pixels(ff,img)
        receipt["server"]=k.server_info
        k.call("get_project")
    return receipt

def impossible(binary,out,plates):
    # Do not manufacture a host OOM: force a clearly impossible *declared*
    # render plan with a large canvas/heap ratio. The user must get an error and
    # the same stdio session must remain available. No file or decoder is needed.
    env={"KIMO_MEM_MB":"192","KIMO_THREADS":"1","KIMO_SPECTATOR":"off","KIMO_AUTO_PROXY":"off","KIMO_OBSERVE":"off"}
    target=out/"must-not-publish.mp4"
    with patch.dict(os.environ,env),Kimo(str(binary),timeout=45) as k:
        k.call("project_set",width=1920,height=1080,fps=24)
        t=k.call("add_track")["track_id"]
        c=k.call("add_clip",track_id=t,source_type="solid",color=[.2,.1,.4],start=0,duration=1)["clip_id"]
        # Add graph fan-out whose broad live frontier cannot fit in 192 MiB.
        nodes=[{"id":f"plate_{i:02}","type":"solid","params":{"color":[i/24,.2,.6,1]}} for i in range(24)]
        frontier=[n["id"] for n in nodes]
        while len(frontier)>1:
            next_frontier=[]
            for i in range(0,len(frontier),2):
                if i+1==len(frontier):next_frontier.append(frontier[i]);continue
                nid=f"pair_{len(nodes):02}";nodes.append({"id":nid,"type":"blend","inputs":{"a":frontier[i],"b":frontier[i+1]}});next_frontier.append(nid)
            frontier=next_frontier
        graph={"nodes":nodes,"output":frontier[0]}
        # The default fast evidence path formerly panicked *outside* the
        # guarded edit worker here and killed the live MCP server.
        edit=k.call("add_vfx_graph",clip_id=c,graph=graph,observe="fast")
        err=edit.get("observe",{}).get("render_error","")
        assert "memory" in err.lower() or "workspace" in err.lower(),edit
        before=k.call("get_project")
        try:
            k.call("add_vfx_graph",clip_id=c,graph=graph,effect_id=edit["effect_id"],
                   mix=.5,observe="off",expect=[{"luma":[0,1],"at":.5}])
        except KimoError as e:
            assert "rolled back" in str(e).lower() and "memory" in str(e).lower(),str(e)
        else:raise AssertionError("unavailable evidence must not certify an expectation")
        assert k.call("get_project")==before,"failed expectation changed the project"
        try:k.call("export",path=str(target),start=0,end=1/24,audio=False,low_memory=True)
        except KimoError as e:
            assert any(s in str(e).lower() for s in ("memory","budget","available")),str(e)
            result=str(e)
        else:raise AssertionError("impossible graph export unexpectedly approved")
        assert not target.exists()
        k.call("get_project")
        return result

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("output",type=Path);p.add_argument("--baseline",action="store_true");p.add_argument("--skip-refusal",action="store_true");a=p.parse_args()
    binary=a.binary.resolve();o=a.output.resolve();o.mkdir(parents=True,exist_ok=False)
    ff=shutil.which("ffmpeg");assert ff and os.name=="posix","requires Linux with FFmpeg"
    plate=o/"plates";plate.mkdir()
    for i in range(8):png(plate/f"plate{i:02}.png",i)
    w=o/"ffmpeg";w.write_text("#!"+sys.executable+"\n"+WRAPPER);w.chmod(0o755)
    results={"serial":run(binary,o,ff,plate,1,o/"trace-1.log"),"three":run(binary,o,ff,plate,3,o/"trace-3.log")}
    assert results["serial"]["pixels_sha256"]==results["three"]["pixels_sha256"],results
    if not a.skip_refusal:results["clean_refusal"]=impossible(binary,o,plate)
    results["worker_cap_honored"]=all(r["peak_calls"]<=r["worker_cap"] for r in (results["serial"],results["three"]))
    (o/"receipt.json").write_text(json.dumps(results,indent=2)+"\n");print(json.dumps(results,indent=2))
    assert a.baseline or results["worker_cap_honored"],"FFmpeg decoding exceeded configured worker cap"

if __name__=="__main__":main()

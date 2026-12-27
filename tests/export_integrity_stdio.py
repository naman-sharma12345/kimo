"""Actual MCP red/green of source revisions, persisted chunk SHA and changed chunk grids."""
import argparse, hashlib, json, os, struct, subprocess, sys
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"examples"))
from mcp_client import Kimo

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
def bmp(rgb):
    return struct.pack("<2sIHHI",b"BM",246,0,0,54)+struct.pack("<IIIHHIIIIII",40,8,8,1,24,0,192,2835,2835,0,0)+bytes(rgb[::-1])*64
def revise(path,b):
    old=path.stat(); before=sha(path)
    path.write_bytes(b); os.utime(path,ns=(old.st_atime_ns,old.st_mtime_ns))
    new=path.stat(); after=sha(path)
    assert (old.st_mtime_ns,old.st_size)==(new.st_mtime_ns,new.st_size) and before!=after
    return {"size":old.st_size,"mtime_ns":old.st_mtime_ns,"before":before,"after":after}
def frames(path):
    return int(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-count_frames","-show_entries","stream=nb_read_frames","-of","csv=p=0",str(path)]).strip())
def pixels(path):
    return hashlib.sha256(subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-map","0:v:0","-f","rawvideo","-pix_fmt","rgba","-"])).hexdigest()
def main():
    p=argparse.ArgumentParser(); p.add_argument("binary",type=Path);p.add_argument("out",type=Path);p.add_argument("--baseline",action="store_true");a=p.parse_args()
    r=a.out.resolve();r.mkdir(parents=True,exist_ok=False)
    os.environ.update(KIMO_THREADS="1",KIMO_MEM_MB="512",KIMO_AUTO_PROXY="off",KIMO_INLINE_IMAGES="0",KIMO_OBSERVE="off")
    report={"binary_sha":sha(a.binary)}
    src=r/"original.bmp";src.write_bytes(bmp((255,0,0)))
    with Kimo(str(a.binary.resolve()),timeout=90) as k:
        report["server"]=k.server_info
        c=k.call;c("project_set",width=64,height=36,fps=24)
        track=c("add_track")["track_id"];asset=c("import_media",path=str(src))["asset_id"]
        clip=c("add_clip",track_id=track,source_type="media",asset_id=asset,start=0,duration=1)["clip_id"]
        m0=c("export_manifest",chunk_s=.5)
        rs=revise(src,bmp((0,0,255)))
        m1=c("export_manifest",chunk_s=.5);ex=c("explain_invalidation",previous=m0)
        keys=lambda m:[v["key"] for v in m["chunks"]]
        assert ex["stale"]==(0 if a.baseline else 2)
        assert (keys(m0)[0]==keys(m0)[1])==a.baseline
        report["source"]=dict(rs,reported_before=m0["clips"][clip]["files"],reported_after=m1["clips"][clip]["files"],stale=ex["stale"],keys_before=keys(m0),keys_after=keys(m1))
    with Kimo(str(a.binary.resolve()),timeout=120) as k:
        c=k.call;c("project_set",width=64,height=36,fps=24)
        t=c("add_track")["track_id"];c("add_shape",track_id=t,shape="rect",width=12,height=12,start=0,duration=1)
        out=r/"master.mp4"
        def run(tool,dt):
            return c(tool,path=str(out),chunk_s=dt,wait=True,fast=False,hybrid=False)["status"]
        first=run("export_job_start",.5);assert first["state"]=="done",first
        assert frames(out)==24; d=Path(str(out)+".chunks");chunk=d/"chunk_00000.mp4";index=d/"index.json"
        chunk.write_bytes(chunk.read_bytes()+struct.pack(">I4s4s",12,b"free",b"orig"))
        i=json.loads(index.read_text());i["chunks"]["0"].update(bytes=chunk.stat().st_size,sha256=sha(chunk));index.write_text(json.dumps(i))
        resumed=run("resume_job",.5);assert resumed["state"]=="done" and resumed["result"]["reused"]==[0,1],resumed
        exact=pixels(out);rt=revise(chunk,chunk.read_bytes()[:-4]+b"edit");assert frames(chunk)==12
        repaired=run("resume_job",.5)
        assert repaired["state"]=="done",repaired
        if a.baseline:
            assert repaired["result"]["reused"]==[0,1] and not repaired["result"]["rendered"],repaired
        else:
            assert repaired["result"]["reused"]==[1] and [(x["index"],x["reason"]) for x in repaired["result"]["rendered"]]==[(0,"file_hash_mismatch")],repaired
        assert pixels(out)==exact
        report["chunk"]=dict(rt,result=repaired["result"],decoded_sha=exact)
        grid=run("export_job_start",.25)
        report["grid"]={"status":grid,"decoded_frames":frames(out),"requested_frames":24}
        if a.baseline:
            # A failed grid is also unsafe/unusable, but observed result must
            # be reported rather than pretending a wrong-length success.
            assert grid["state"]!="done" or frames(out)!=24 or grid["result"]["reused"],grid
        else:
            assert grid["state"]=="done" and not grid["result"]["reused"] and frames(out)==24,grid
            idx=json.loads(index.read_text())
            assert all(idx["chunks"][str(j)]["range"]==[6*j,6*j+6] and idx["chunks"][str(j)]["frames"]==6 for j in range(4))
            stable=run("resume_job",.25);assert stable["state"]=="done" and stable["result"]["reused"]==[0,1,2,3],stable
            report["grid"]["repaired_resume"]=stable["result"]["reused"]
    (r/"receipt.json").write_text(json.dumps(report,indent=2)); print(json.dumps(report,indent=2))
if __name__=="__main__":main()

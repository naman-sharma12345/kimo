#!/usr/bin/env python3
"""Small actual MCP test: same pictures for serial/overlapped batches.
Optional matching baseline executable compares old/new decoded frame hashes.
No external footage, music, or high-res rendering.
"""
from pathlib import Path
import argparse,hashlib,json,os,struct,subprocess,sys,tempfile,time
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"examples"))
from mcp_client import Kimo,KimoError

def frames(path):
    text=subprocess.check_output(["ffmpeg","-v","error","-i",str(path),"-map","0:v","-f","framehash","-"]).decode()
    return [line.split(",")[-1].strip() for line in text.splitlines() if not line.startswith("#")]

def run(exe,d,source,workers,complex_graph):
    d.mkdir(parents=True,exist_ok=True)
    env={"KIMO_MEM_MB":"3072","KIMO_THREADS":str(workers),"KIMO_INLINE_IMAGES":"0","KIMO_SPECTATOR":"off","KIMO_OBSERVE":"off","KIMO_AUTO_PROXY":"off"}
    with patch.dict(os.environ,env),Kimo(str(exe),timeout=180) as k:
        c=k.call
        c("project_set",width=160,height=90,fps=24)
        a=c("import_media",path=str(source))["asset_id"]
        tr=c("add_track")["track_id"]
        c("add_clip",track_id=tr,asset_id=a,source_type="media",start=0,duration=0.75)
        overlay=c("add_track")["track_id"]
        clip=c("add_shape",track_id=overlay,shape="rect",width=40,height=32,
             start=0,duration=0.75,fill=[0.85,0.2,0.5,0.45],corner_radius=4)["clip_id"]
        if complex_graph:
            graph={"nodes":[
                {"id":"a","type":"transform","inputs":{"source":"__frame__"},"params":{"x":2}},
                {"id":"b","type":"transform","inputs":{"source":"__frame__"},"params":{"y":3}},
                {"id":"out","type":"blend","inputs":{"a":"a","b":"b"}}
            ],"output":"out"}
            c("add_vfx_graph",clip_id=clip,graph=graph)
        out=d/"video.mp4"
        start=time.monotonic()
        q=c("export",path=str(out),audio=False,low_memory=True,crf=18)
        hashes=frames(out)
        assert len(hashes)==18 and abs(q["duration"]-.75)<1e-7,(q,hashes)
        return {"profile":c("kimo_info")["profile"],"engine":c("kimo_info")["commit"],"threads":workers,
                "graph":complex_graph,"frames":len(hashes),"hashes":hashes,
                "sequence_sha256":hashlib.sha256("".join(hashes).encode()).hexdigest(),
                "elapsed_seconds":time.monotonic()-start}

def alpha_run(exe,d,workers):
    d.mkdir(parents=True,exist_ok=True)
    env={"KIMO_MEM_MB":"512","KIMO_THREADS":str(workers),"KIMO_INLINE_IMAGES":"0",
         "KIMO_SPECTATOR":"off","KIMO_OBSERVE":"off","KIMO_AUTO_PROXY":"off"}
    with patch.dict(os.environ,env),Kimo(str(exe),timeout=120) as k:
        c=k.call
        c("project_set",width=64,height=36,fps=24)
        track=c("add_track")["track_id"]
        c("add_shape",track_id=track,shape="rect",width=32,height=20,
          fill=[0.85,0.2,0.5,0.5],start=0,duration=0.5)
        q=c("export_alpha",path=str(d/"a_%04d.png"),format="png16",start=0,end=10/24)
        paths=sorted(d.glob("a_*.png"))
        assert len(paths)==10 and abs(q["duration"]-10/24)<1e-7,q
        hashes=[]
        for path in paths:
            raw=subprocess.check_output(["ffmpeg","-v","error","-i",str(path),"-pix_fmt","rgba64le","-f","rawvideo","-"])
            assert len(raw)==64*36*8
            center=struct.unpack_from("<4H",raw,(18*64+32)*8)
            corner=struct.unpack_from("<4H",raw,0)
            assert center[3]==32768 and corner[3]==0,(center,corner)
            hashes.append(hashlib.sha256(raw).hexdigest())
        return {"engine":c("kimo_info")["commit"],"threads":workers,"frames":10,
                "hashes":hashes,"center_rgba16":center,"corner_rgba16":corner,
                "sequence_sha256":hashlib.sha256("".join(hashes).encode()).hexdigest()}

def reject(exe,d):
    env={"KIMO_MEM_MB":"192","KIMO_THREADS":"4","KIMO_INLINE_IMAGES":"0","KIMO_OBSERVE":"off","KIMO_SPECTATOR":"off"}
    out=d/"must-not-exist.mp4"
    with patch.dict(os.environ,env),Kimo(str(exe),timeout=60) as k:
        c=k.call
        c("project_set",width=1280,height=720,fps=24)
        tr=c("add_track")["track_id"]
        clip=c("add_shape",track_id=tr,shape="rect",width=80,height=80,start=0,duration=0.1)["clip_id"]
        leaves=[{"id":f"n{i:02d}","type":"solid","params":{"color":[0.1,0.2,0.3,0.5]}} for i in range(24)]
        nodes=list(leaves); cur=[n["id"] for n in leaves]
        while len(cur)>1:
            nxt=[]
            for j in range(0,len(cur),2):
                if j+1==len(cur):nxt.append(cur[j]);continue
                name=f"m{len(nodes):02d}"
                nodes.append({"id":name,"type":"blend","inputs":{"a":cur[j],"b":cur[j+1]}})
                nxt.append(name)
            cur=nxt
        c("add_vfx_graph",clip_id=clip,graph={"nodes":nodes,"output":cur[0]})
        try:c("export",path=str(out),audio=False,low_memory=True)
        except KimoError as e:
            assert "memory" in e.text or "MB" in e.text,e
            assert not out.exists()
            assert c("kimo_info")
            return {"cap_mib":192,"responsive":True,"error":e.text}
        raise AssertionError("impossible render was admitted")

def main(binary, baseline):
    binary=binary.resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-batch-plan-") as td:
        root=Path(td); source=root/"source.mp4"
        subprocess.run(["ffmpeg","-v","error","-y","-f","lavfi","-i","testsrc2=s=160x90:r=24:d=0.75",
                        "-c:v","libx264","-threads","1","-pix_fmt","yuv420p",str(source)],check=True)
        result={}
        for graph in (False,True):
            a=run(binary,root/f"serial-{graph}",source,1,graph)
            b=run(binary,root/f"parallel-{graph}",source,3,graph)
            assert a["hashes"]==b["hashes"],(a,b)
            result[str(graph)]={"serial":a,"parallel":b,"thread_exact":True}
            if baseline:
                old=run(baseline.resolve(),root/f"baseline-{graph}",source,3,graph)
                assert old["hashes"]==a["hashes"],(old,a)
                result[str(graph)]["baseline_exact"]=True
                result[str(graph)]["baseline"]=old
        a=alpha_run(binary,root/"alpha-serial",1)
        b=alpha_run(binary,root/"alpha-parallel",3)
        assert a["hashes"]==b["hashes"],(a,b)
        result["png16_alpha"]={"serial":a,"parallel":b,"thread_exact":True}
        if baseline:
            old=alpha_run(baseline.resolve(),root/"alpha-baseline",3)
            assert old["hashes"]==a["hashes"],(old,a)
            result["png16_alpha"]["baseline_exact"]=True
            result["png16_alpha"]["baseline"]=old
        result["refusal"]=reject(binary,root)
        print(json.dumps(result,indent=2))
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path);p.add_argument("--baseline",type=Path)
    a=p.parse_args();main(a.binary,a.baseline)

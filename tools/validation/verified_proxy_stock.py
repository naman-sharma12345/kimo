"""Actual Kimo verified lossless registered proxy proof on reviewed CC0 stock.
Compares all native YUV420P ordinal hashes independently, actual preview
entry-point frames with originals, and original-only final export behavior.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
from PIL import Image,ImageDraw
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError

FRAMES=[0,1,31,73,120,172]
TAGS=["color_range","color_space","color_primaries","color_transfer","chroma_location"]

def sha(p):
    h=hashlib.sha256()
    with p.open("rb") as f:
        while b:=f.read(1<<20):h.update(b)
    return h.hexdigest()

def independent(path):
    data=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),
        "-map","0:v:0","-an","-sn","-dn","-c:v","rawvideo","-pix_fmt","yuv420p","-threads:v","1",
        "-fps_mode","passthrough","-f","framehash","-hash","sha256","-"],text=True)
    rows=[]
    for l in data.splitlines():
        if l.startswith("#"):continue
        i,dts,pts,dur,n,digest=map(str.strip,l.split(","))
        assert (int(pts),int(dts),int(dur))==(len(rows),len(rows),1)
        rows.append((int(n),digest))
    return rows

def evidence(path):
    return json.loads(subprocess.check_output(["ffprobe","-v","error","-threads","1",
        "-select_streams","v:0","-show_entries","stream=codec_name,r_frame_rate,avg_frame_rate,time_base,pix_fmt,width,height,"+",".join(TAGS)+
        ":frame=best_effort_timestamp,key_frame,pict_type,width,height","-of","json",str(path)]))

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,type=Path,required=True)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);src=a.stock.resolve()
    assert hashlib.sha1(src.read_bytes()).hexdigest()=="3835d09b8ed499b1f808c39789da5be9c7990381"
    original_sha=sha(src);engine=str(a.engine.resolve());dest=out/"verified.mp4"
    with Kimo(engine) as k:
        k.call("new_project",width=320,height=180,fps=25,render_quality="current")
        aid=k.call("import_media",path=str(src))["asset_id"];tid=k.call("add_track")["track_id"]
        k.call("add_clip",track_id=tid,source_type="media",asset_id=aid,start=0,duration=173/25)
        before={}
        for n in FRAMES:
            p=out/f"original-{n:03}.png";resp=k.call("render_frame",time=n/25,path=str(p),inline="never")
            assert not resp["proxy_assets"];before[n]=p
        q=k.call("proxy_generate_verified",asset_id=aid,path=str(dest),timeout_seconds=300)["proxy"]
        assert q["verified_cfr"]["version"]==1 and q["frames"]==173
        k.call("proxy_set_enabled",enabled=True);after={}
        for n in FRAMES:
            p=out/f"verified-{n:03}.png";resp=k.call("render_frame",time=n/25,path=str(p),inline="never")
            assert resp["proxy_assets"]==[aid],resp
            assert Image.open(p).convert("RGBA").tobytes()==Image.open(before[n]).convert("RGBA").tobytes()
            after[n]=p
        # Save before deliberately corrupting only our disposable generated proxy.
        project=out/"verified.kimo";k.call("save_project",path=str(project))
        final=out/"final";final.mkdir()
        k.call("export_alpha",format="png16",path=str(final/"f_%03d.png"),start=0,end=2/25)
        assert len(list(final.glob("*.png")))==2
        data=dest.read_bytes();mt=dest.stat().st_mtime_ns
        try:
            wrong=bytearray(data);wrong[-1]^=1;dest.write_bytes(wrong)
            import os
            os.utime(dest,ns=(dest.stat().st_atime_ns,mt))
            failure=out/"stale-must-not-render.png"
            try:k.call("render_frame",time=0,path=str(failure),inline="never")
            except KimoError as e:refusal=str(e);assert "identity mismatch" in refusal
            else:raise AssertionError("same-stat stale preview accepted")
            assert not failure.exists()
            final2=out/"final-original-only";final2.mkdir()
            k.call("export_alpha",format="png16",path=str(final2/"f_%03d.png"),start=0,end=2/25)
            for f in final.glob("*.png"):assert f.read_bytes()==(final2/f.name).read_bytes()
        finally:
            dest.write_bytes(data);os.utime(dest,ns=(dest.stat().st_atime_ns,mt))
    s,p=evidence(src),evidence(dest)
    assert len(s["frames"])==len(p["frames"])==173
    assert all(f["key_frame"]==1 and f["pict_type"]=="I" for f in p["frames"])
    from fractions import Fraction
    for native in [s,p]:
        stream=native["streams"][0];tb=Fraction(stream["time_base"])
        assert all(f["best_effort_timestamp"]*tb==Fraction(i,25) for i,f in enumerate(native["frames"]))
    for key in TAGS:assert s["streams"][0][key]==p["streams"][0][key]
    raw1,raw2=independent(src),independent(dest);assert raw1==raw2 and len(raw1)==173
    witness=hashlib.sha256("\n".join(digest for _,digest in raw1).encode()).hexdigest()
    assert witness==q["verified_cfr"]["native_yuv420p_frame_hashes_sha256"]
    assert sha(src)==original_sha
    canvas=Image.new("RGB",(320*3,2*210),(20,24,30));dr=ImageDraw.Draw(canvas)
    for col,n in enumerate([31,73,172]):
        for j,(label,files) in enumerate([("original",before),("verified",after)]):
            x,y=col*320,j*210;canvas.paste(Image.open(files[n]).convert("RGB"),(x,y));dr.text((x+5,y+185),f"{label} | frame {n}",fill="white")
    canvas.save(out/"verified-preview-contact.png")
    report={"engine_sha256":sha(Path(engine)),"source_sha256":original_sha,"proxy_sha256":sha(dest),
        "source":"Mt Hood Aerial View / Pastelitodepapa / CC0","source_rate":"25/1",
        "native_picture_count":173,"independent_native_yuv420p_frame_hashes_sha256":witness,"all_proxy_pictures_intra":True,"all_native_yuv420p_sha256_equal":True,
        "decoded_native_bytes_compared":sum(n for n,_ in raw1),"actual_preview_frames":FRAMES,
        "actual_preview_rgba_bytes_compared":len(FRAMES)*320*180*4,
        "same_stat_preview_refusal":refusal,"final_native_export_independent_of_proxy":True,
        "source_bytes":src.stat().st_size,"proxy_bytes":dest.stat().st_size,
        "note":"Lossless large intra proxy; scoped exact pixel/clock proof, not a hardware performance or Adobe benchmark."}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))
if __name__=="__main__":main()

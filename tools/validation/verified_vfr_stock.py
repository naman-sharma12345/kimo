"""Native verified VFR source-clock monitor proof on a tagged real-stock derivative.

The original CC0 speedboat WebM lacks complete color declarations. Prepare a
small independently authored CFR-free derivative with explicit SDR tags and
the original 24 presentation times, including its genuine dropped-frame gap.
Kimo then verifies lossless proxying of those actual derivative pixels/PTS.
"""
import argparse,hashlib,json,os,subprocess,sys
from pathlib import Path
from PIL import Image,ImageDraw
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError

def file_sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def ff(args):return subprocess.check_output(["ffmpeg","-v","error","-threads","1"]+list(args))
def show(path):
    return json.loads(subprocess.check_output(["ffprobe","-v","error","-threads","1","-select_streams","v:0",
        "-show_entries","stream=r_frame_rate,avg_frame_rate,time_base,duration_ts,color_range,color_space,color_transfer,color_primaries,chroma_location:frame=best_effort_timestamp,duration,key_frame,pict_type",
        "-of","json",str(path)]))
def hashes(path):
    data=ff(["-i",str(path),"-map","0:v:0","-an","-sn","-dn","-pix_fmt","yuv420p","-c:v","rawvideo","-threads:v","1",
        "-enc_time_base","1:1000","-fps_mode","passthrough","-f","framehash","-hash","sha256","-"]).decode()
    rows=[]
    for line in data.splitlines():
        if line.startswith("#"):continue
        _,dts,pts,dur,size,sha=map(str.strip,line.split(","))
        rows.append((int(pts),int(size),sha))
    return rows
def raw(path,i):
    return ff(["-i",str(path),"-map","0:v:0","-an","-vf",f"select=eq(n\\,{i})","-filter_threads","1","-frames:v","1",
        "-threads:v","1","-pix_fmt","rgba","-f","rawvideo","-"])

def author(stock,path):
    subprocess.run(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(stock),"-an",
        "-vf","scale=320:180:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,setsar=1",
        "-frames:v","24","-filter_threads","1","-c:v","libx264","-qp","0","-g","1","-bf","0","-pix_fmt","yuv420p","-threads:v","1",
        "-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709","-color_range","tv","-colorspace","bt709",
        "-color_primaries","bt709","-color_trc","bt709","-chroma_sample_location","left","-enc_time_base","1:1000",
        "-video_track_timescale","1000","-fps_mode","passthrough","-f","mp4","-n",str(path)],check=True)
def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,type=Path,required=True)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);stock=a.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    original_sha=file_sha(stock);source=out/"explicit_sdr_vfr.mov.mp4";author(stock,source)
    source_sha=file_sha(source);p=out/"verified-vfr.mp4";engine=str(a.engine.resolve())
    original_pts=[v["best_effort_timestamp"] for v in show(stock)["frames"][:24]]
    source_info=show(source);source_pts=[v["best_effort_timestamp"] for v in source_info["frames"]]
    assert source_pts==original_pts and source_pts[11:13]==[440,520]
    with Kimo(engine) as k:
        k.call("new_project",width=320,height=180,fps=24,render_quality="current")
        aid=k.call("import_media",path=str(source))["asset_id"]
        tr=k.call("add_track")["track_id"];k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=0,duration=1)
        before=out/"ordinary.png";k.call("render_frame",time=.5,path=str(before),inline="never")
        reference=out/"original-final";reference.mkdir()
        k.call("export_alpha",format="png16",path=str(reference/"f_%03d.png"),start=0,end=2/24)
        assert len(list(reference.glob("*.png")))==2
        q=k.call("proxy_generate_verified_vfr",asset_id=aid,path=str(p))["proxy"];m=q["verified_vfr"]
        assert (m["source_time_base_num"],m["source_time_base_den"],m["exclusive_end_tick"])==(1,1000,1000)
        assert m["presentation_ticks"]==source_pts and not q["eligible"]
        k.call("proxy_set_enabled",enabled=True)
        ordinary=out/"ordinary-vfr-bound.png";r=k.call("render_frame",time=.5,path=str(ordinary),inline="never")
        assert r["proxy_assets"]==[] and Image.open(before).tobytes()==Image.open(ordinary).tobytes()
        checks=[(440,11),(480,11),(519,11),(520,12),(560,13),(999,23)]
        receipts=[];pictures=[]
        for tick,i in checks:
            path=out/f"native-tick-{tick}.png";r=k.call("proxy_preview_verified_vfr",asset_id=aid,source_tick=tick,path=str(path))
            assert r["source_ordinal"]==i and r["source_pts"]==source_pts[i]
            want=raw(source,i);assert r["display_rgba8_sha256"]==hashlib.sha256(want).hexdigest()
            assert Image.open(path).convert("RGBA").tobytes()==want
            receipts.append(r);pictures.append(path)
        saved=out/"vfr-proof.kimo";k.call("save_project",path=str(saved))
        reject=out/"exclusive-end.png"
        try:k.call("proxy_preview_verified_vfr",asset_id=aid,source_tick=1000,path=str(reject))
        except KimoError as e:exclusive=str(e);assert not reject.exists()
        else:raise AssertionError("exclusive out accepted")
        b=p.read_bytes();mt=p.stat().st_mtime_ns
        try:
            corrupt=bytearray(b);corrupt[-1]^=1;p.write_bytes(corrupt);os.utime(p,ns=(p.stat().st_atime_ns,mt))
            try:k.call("proxy_preview_verified_vfr",asset_id=aid,ordinal=11,path=str(reject))
            except KimoError as e:stale=str(e);assert "identity mismatch" in stale and not reject.exists()
            else:raise AssertionError("same-stat corrupt VFR proxy accepted")
            target=out/"final-native";target.mkdir()
            k.call("export_alpha",format="png16",path=str(target/"f_%03d.png"),start=0,end=2/24)
            assert len(list(target.glob("*.png")))==2
            for before_png in sorted(reference.glob("*.png")):
                assert before_png.read_bytes()==(target/before_png.name).read_bytes()
        finally:p.write_bytes(b);os.utime(p,ns=(p.stat().st_atime_ns,mt))
        # A different, structurally plausible project map must be refused even
        # when both actual media files and their stored full digests are unchanged.
        v=json.loads(saved.read_text());v["proxies"]["entries"][aid]["verified_vfr"]["presentation_ticks"][12]=521
        tampered=out/"one-tick-wrong-map.kimo";tampered.write_text(json.dumps(v))
        k.call("load_project",path=str(tampered))
        try:k.call("proxy_preview_verified_vfr",asset_id=aid,source_tick=520,path=str(reject))
        except KimoError as e:clock=str(e);assert "packet clock differs" in clock and not reject.exists()
        else:raise AssertionError("plausible but wrong persisted interval map accepted")
        k.call("load_project",path=str(saved))
        # A same-stat original rewrite cannot silently revoke the earlier trust
        # binding or replace it by generating a different proxy.
        original=source.read_bytes();source_mt=source.stat().st_mtime_ns
        try:
            corrupt=bytearray(original);corrupt[-1]^=1;source.write_bytes(corrupt);os.utime(source,ns=(source.stat().st_atime_ns,source_mt))
            try:k.call("proxy_preview_verified_vfr",asset_id=aid,ordinal=11,path=str(reject))
            except KimoError as e:stale_original=str(e);assert "original content identity" in stale_original and not reject.exists()
            else:raise AssertionError("same-stat original rewrite accepted")
            new_proxy=out/"refuse-regeneration.mp4"
            try:k.call("proxy_generate_verified_vfr",asset_id=aid,path=str(new_proxy))
            except KimoError as e:regenerate=str(e);assert "prior registered proxy" in regenerate and not new_proxy.exists()
            else:raise AssertionError("previous original identity silently rebound")
        finally:source.write_bytes(original);os.utime(source,ns=(source.stat().st_atime_ns,source_mt))
    source_rows=hashes(source);proxy_rows=hashes(p);assert source_rows==proxy_rows and len(source_rows)==24
    assert m["native_yuv420p_frame_sha256"]==[r[2] for r in source_rows]
    info=show(p);assert [v["best_effort_timestamp"] for v in info["frames"]]==source_pts
    assert all(v["pict_type"]=="I" and v["key_frame"]==1 for v in info["frames"])
    assert info["streams"][0]["duration_ts"]==1000
    for field in ("time_base","color_range","color_space","color_transfer","color_primaries","chroma_location"):
        assert info["streams"][0][field]==source_info["streams"][0][field]
    assert file_sha(stock)==original_sha and file_sha(source)==source_sha
    canvas=Image.new("RGB",(320*3,2*210),(20,24,30));dr=ImageDraw.Draw(canvas)
    for j,((tick,ordinal),pic) in enumerate(zip(checks,pictures)):
        x,y=(j%3)*320,(j//3)*210;canvas.paste(Image.open(pic).convert("RGB"),(x,y));dr.text((x+5,y+185),f"{tick} ms | native ordinal {ordinal}",fill="white")
    canvas.save(out/"vfr-gap-native-preview.png")
    report={"engine_sha256":file_sha(Path(engine)),"stock_sha256":original_sha,"stock_derivative_sha256":source_sha,"proxy_sha256":file_sha(p),
        "source_pts_ms":source_pts,"exclusive_end_ms":1000,"complete_native_bytes_compared":sum(row[1] for row in source_rows),
        "native_ordinal_view_checks":checks,"actual_view_rgba_bytes_compared":len(checks)*320*180*4,
        "all_proxy_pictures_intra":True,"ordinary_timeline_uses_original":True,"final_native_export_ignores_stale_proxy":True,
        "exclusive_end_refusal":exclusive,"same_stat_proxy_refusal":stale,"wrong_persisted_interval_refusal":clock,
        "same_stat_original_refusal":stale_original,"prior_original_regeneration_refusal":regenerate,
        "original_final_rgba16_pixels_compared":2*320*180,
        "original_final_png_sha256":[file_sha(path) for path in sorted(reference.glob("*.png"))],
        "receipts":receipts,
        "scope":"real stock-derived explicitly interpreted SDR original preserving native stock presentation times; no arbitrary source/VFR speed claim"}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))
if __name__=="__main__":main()

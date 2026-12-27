"""Actual stock cut-track verified VFR draft with exact source/record clocks.

CC0 speedboat retains its real original VFR 440..520 ms presentation gap.
CC0 Mount Hood is separately authored with two deliberately dropped native
pictures, preserving retained PTS. Both small stock-derived SDR plates have
explicit declared color/raster interpretation; the proof is not a claim to
recover missing source images or original camera color calibration.
"""
import argparse
from bisect import bisect_right
from fractions import Fraction
import hashlib
import json
import os
import subprocess
from pathlib import Path
from PIL import Image,ImageDraw
from verified_vfr_stock import Kimo,KimoError,author,file_sha,raw,show

RATE=Fraction(30000,1001)
FIRST,END=123,147
WIDTH,HEIGHT=320,180
FRAME_BYTES=WIDTH*HEIGHT*3//2


def record_time(rf):return float(Fraction(rf)/RATE)


def author_mountain(stock,dest):
    subprocess.run(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(stock),"-an","-vf",
        "trim=end_frame=24,select=not(eq(n\\,5)+eq(n\\,13)),scale=320:180:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,setsar=1",
        "-filter_threads","1","-c:v","libx264","-qp","0","-g","1","-bf","0","-pix_fmt","yuv420p","-threads:v","1",
        "-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709","-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-chroma_sample_location","left",
        "-enc_time_base","1:1000","-video_track_timescale","1000","-fps_mode","passthrough","-f","mp4","-n",str(dest)],check=True)


def yuv(path):
    return subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-map","0:v:0","-an","-pix_fmt","yuv420p","-c:v","rawvideo","-threads:v","1","-fps_mode","passthrough","-f","rawvideo","-"])


def export_pair(k,folder):
    folder.mkdir();k.call("export_alpha",format="png16",path=str(folder/"f_%03d.png"),start=record_time(128),end=record_time(130))
    paths=sorted(folder.glob("*.png"));assert len(paths)==2 and all(p.read_bytes()[24:26]==b"\x10\x06" for p in paths)
    return paths


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","ocean","mountain","out"):ap.add_argument("--"+key,type=Path,required=True)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);engine=str(a.engine.resolve())
    original=[a.ocean.resolve(),a.mountain.resolve()];assert [hashlib.sha1(f.read_bytes()).hexdigest() for f in original]==["c696ff910e3b1f0812b418f39902f472d5be1b8b","3835d09b8ed499b1f808c39789da5be9c7990381"]
    original_hashes=[file_sha(p) for p in original];sources=[out/"ocean-native-vfr.mp4",out/"mountain-authored-vfr.mp4"]
    author(original[0],sources[0]);author_mountain(original[1],sources[1]);source_hashes=[file_sha(s) for s in sources]
    pts=[[f["best_effort_timestamp"] for f in show(s)["frames"]] for s in sources]
    assert pts[0]==[f["best_effort_timestamp"] for f in show(original[0])["frames"][:24]] and pts[0][11:13]==[440,520]
    assert pts[1]==[f["best_effort_timestamp"] for i,f in enumerate(show(original[1])["frames"][:24]) if i not in (5,13)]
    assert pts[1][4:6]==[160,240] and pts[1][11:13]==[480,560]
    source_bytes=[yuv(s) for s in sources];assert [len(b) for b in source_bytes]==[len(p)*FRAME_BYTES for p in pts]
    proxies=[out/"ocean-verified-vfr.mp4",out/"mountain-verified-vfr.mp4"];forbidden=out/"must-not-publish.mp4";refusals={}
    with Kimo(engine) as k:
        k.call("new_project",width=WIDTH,height=HEIGHT,fps=float(RATE),render_quality="current")
        assets=[k.call("import_media",path=str(s))["asset_id"] for s in sources];track=k.call("add_track",name="verified review cut track")["track_id"]
        specs=[(0,120,9,353),(1,129,12,159),(0,141,6,440)]
        # Add cuts out of chronological order so track planning must use
        # authored half-open clocks rather than insertion/stack order.
        clips={}
        for j in (2,0,1):
            si,begin,length,offset=specs[j];clips[j]=k.call("add_clip",track_id=track,source_type="media",asset_id=assets[si],start=record_time(begin),duration=record_time(length),in_point=offset/1000)["clip_id"]
        baseline=[]
        for rf in (125,132):
            p=out/f"ordinary-original-{rf}.png";k.call("render_frame",time=record_time(rf),path=str(p),inline="never");baseline.append(p)
        original_final=export_pair(k,out/"original-final")
        for aid,p,clock in zip(assets,proxies,pts):
            m=k.call("proxy_generate_verified_vfr",asset_id=aid,path=str(p))["proxy"]["verified_vfr"]
            assert m["presentation_ticks"]==clock and (m["source_time_base_num"],m["source_time_base_den"])==(1,1000)
        k.call("proxy_set_enabled",enabled=True)
        draft=out/"verified-record-cut-track.mp4"
        request={"track_id":track,"record_in_frame":FIRST,"record_out_exclusive_frame":END}
        report=k.call("proxy_preview_verified_vfr_track",**request,path=str(draft))
        assert report["frames"]==END-FIRST and report["draft_only"] and report["source_monitor_only"] and not report["timeline_proxy_substitution"] and not report["audio"]
        assert report["native_lossless"] and report["all_intra"] and report["output_sha256"]==file_sha(draft)
        rows=report["record_frames"];assert len(rows)==END-FIRST
        expected=[];unique=set();selected=[]
        for i,rf in enumerate(range(FIRST,END)):
            j=next(j for j,(_,start,n,_) in enumerate(specs) if start<=rf<start+n)
            si,begin,length,offset=specs[j];loc=Fraction(offset)+Fraction(rf-begin)/RATE*1000;ordinal=bisect_right(pts[si],loc)-1
            row=rows[i];assert row["record_frame"]==rf and row["output_frame"]==i and row["clip_id"]==clips[j] and row["asset_id"]==assets[si]
            assert (row["source_query_tick_num"],row["source_query_tick_den"],row["source_pts"],row["source_ordinal"])==(str(loc.numerator),str(loc.denominator),pts[si][ordinal],ordinal)
            frame=source_bytes[si][ordinal*FRAME_BYTES:(ordinal+1)*FRAME_BYTES];assert len(frame)==FRAME_BYTES and hashlib.sha256(frame).hexdigest()==row["original_picture_yuv420p_sha256"]
            expected.append(frame);unique.add((si,ordinal));selected.append((rf,si,ordinal,loc))
        assert report["native_selected_unique_picture_bytes"]==len(unique)*FRAME_BYTES
        assert report["native_output_picture_bytes"]==len(expected)*FRAME_BYTES
        assert yuv(draft)==b"".join(expected)
        q=show(draft);st=q["streams"][0];assert (st["r_frame_rate"],st["avg_frame_rate"],st["time_base"],st["duration_ts"])==("30000/1001","30000/1001","1/30000",(END-FIRST)*1001)
        sar=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=sample_aspect_ratio","-of","json",str(draft)]))
        assert sar["streams"][0]["sample_aspect_ratio"]=="1:1"
        assert [f["best_effort_timestamp"] for f in q["frames"]]==[i*1001 for i in range(END-FIRST)]
        assert all(f["key_frame"]==1 and f["pict_type"]=="I" for f in q["frames"])
        for s in sources:
            info=show(s)["streams"][0];assert all(st[tag]==info[tag] for tag in ("color_range","color_space","color_primaries","color_transfer","chroma_location"))
        for rf,p in zip((125,132),baseline):
            n=out/f"ordinary-after-{rf}.png";r=k.call("render_frame",time=record_time(rf),path=str(n),inline="never");assert r["proxy_assets"]==[] and Image.open(p).tobytes()==Image.open(n).tobytes()
        saved=out/"verified-cut-track.kimo";k.call("save_project",path=str(saved))
        def deny(label,why):
            try:k.call("proxy_preview_verified_vfr_track",**request,path=str(forbidden))
            except KimoError as e:assert why in str(e) and not forbidden.exists();refusals[label]=str(e);return
            raise AssertionError(f"unexpected {label} success")
        k.call("trim_clip",clip_id=clips[1],duration=record_time(11));deny("record_gap","uncovered");k.call("load_project",path=str(saved))
        k.call("move_clip",clip_id=clips[1],start=record_time(128));deny("overlap","overlapping");k.call("load_project",path=str(saved))
        k.call("set_property",clip_id=clips[1],property="scale",value=1.01);deny("transform","plain forward");k.call("load_project",path=str(saved))
        for j,p in enumerate(sources+proxies):
            old=p.read_bytes();mt=p.stat().st_mtime_ns
            try:
                b=bytearray(old);b[-1]^=1;p.write_bytes(b);os.utime(p,ns=(p.stat().st_atime_ns,mt));deny(f"same_stat_input_{j}","content identity mismatch")
                if j==3:
                    stale=export_pair(k,out/"stale-proxy-final");assert [x.read_bytes() for x in original_final]==[x.read_bytes() for x in stale]
            finally:p.write_bytes(old);os.utime(p,ns=(p.stat().st_atime_ns,mt))
        v=json.loads(saved.read_text());v["proxies"]["entries"][assets[0]]["verified_vfr"]["presentation_ticks"][12]=521
        bad=out/"forged-clock.kimo";bad.write_text(json.dumps(v));k.call("load_project",path=str(bad));deny("forged_clock","packet clock differs")
        k.call("load_project",path=str(saved));refusal_path=out/"occupied.mp4";refusal_path.write_bytes(b"retain this media")
        try:k.call("proxy_preview_verified_vfr_track",**request,path=str(refusal_path))
        except KimoError as e:assert "no overwrite" in str(e) and refusal_path.read_bytes()==b"retain this media";refusals["occupied"]=str(e)
        else:raise AssertionError("occupied output was overwritten")
    assert [file_sha(p) for p in original]==original_hashes and [file_sha(s) for s in sources]==source_hashes
    assert all(yuv(p)==b for p,b in zip(proxies,source_bytes))
    assert not list(out.glob(".kimo-vfr-track-draft-*"))
    canvas=Image.new("RGB",(WIDTH*4,(HEIGHT+34)*2),(20,24,30));draw=ImageDraw.Draw(canvas)
    for j,rf in enumerate((124,125,126,128,129,132,140,141)):
        rec,si,ordinal,loc=selected[rf-FIRST];x,y=j%4*WIDTH,j//4*(HEIGHT+34);canvas.paste(Image.frombytes("RGBA",(WIDTH,HEIGHT),raw(draft,rf-FIRST)).convert("RGB"),(x,y))
        draw.text((x+6,y+HEIGHT+3),f"record {rec} | {'Ocean' if si==0 else 'Mountain'} | {float(loc):.3f} ms",fill="white")
        draw.text((x+6,y+HEIGHT+17),f"native ordinal {ordinal} | exact source picture",fill="white")
    canvas.save(out/"native-vfr-cut-track-proof.png")
    summary={"engine_sha256":file_sha(Path(engine)),"stock_sha256":original_hashes,"stock_derivative_sha256":source_hashes,"proxy_sha256":[file_sha(p) for p in proxies],"original_pts_ms":pts,
        "record_frames":END-FIRST,"exact_native_output_bytes":len(expected)*FRAME_BYTES,"source_ordinal_decodes":len(unique),"exact_unique_native_bytes":len(unique)*FRAME_BYTES,
        "ordinary_preview_original_exact":True,"complete_rgba16_final_pixels_compared":2*WIDTH*HEIGHT,"final_original_png_sha256":[file_sha(p) for p in original_final],
        "refusals":refusals,"receipt":report,"scope":"two real licensed explicitly interpreted SDR stock derivatives; one genuine original timing gap, one deliberately authored dropped-picture clock; selected-track monitor only; no composite, audio or acceleration claim"}
    (out/"proof.json").write_text(json.dumps(summary,indent=2));print(json.dumps(summary,indent=2))


if __name__=="__main__":main()

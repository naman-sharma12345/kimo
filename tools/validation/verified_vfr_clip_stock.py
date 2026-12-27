"""Actual stock-derived native VFR clip monitor proof against exact fractions.

This is a trimmed source monitor, not a timeline composite: Kimo selects
original held pictures from an exact 30000/1001 record clip and an independently
authored 1/1000 source clock. Retains actual CC0 stock PTS, including its gap.
"""
import argparse
from bisect import bisect_right
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
from PIL import Image, ImageDraw
from verified_vfr_stock import Kimo, KimoError, author, file_sha, hashes, raw, show

RATE = Fraction(30000, 1001)
START = 120
LENGTH = 18
IN_MS = 353


def record_seconds(i):
    return float(Fraction(i, 1) / RATE)


def refuse(k, args, why, path):
    try:
        k.call("proxy_preview_verified_vfr_clip", **args, path=str(path))
    except KimoError as e:
        assert why in str(e) and not path.exists(), str(e)
        return str(e)
    raise AssertionError(f"accepted invalid source monitor: {args}")


def export_native(k, folder):
    folder.mkdir()
    k.call("export_alpha", format="png16", path=str(folder / "f_%03d.png"),
           start=record_seconds(START), end=record_seconds(START+2))
    result=sorted(folder.glob("*.png"))
    assert len(result)==2
    assert all(p.read_bytes()[24:26]==b"\x10\x06" for p in result)
    return result


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    for key in ("engine", "stock", "out"):
        ap.add_argument("--" + key, required=True, type=Path)
    args=ap.parse_args();out=args.out.resolve();out.mkdir(parents=True,exist_ok=False)
    engine=str(args.engine.resolve());stock=args.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    stock_sha=file_sha(stock);source=out/"native-tagged-stock.mp4";author(stock,source);original_sha=file_sha(source)
    pts=[v["best_effort_timestamp"] for v in show(source)["frames"]]
    assert pts==[v["best_effort_timestamp"] for v in show(stock)["frames"][:24]] and pts[11:13]==[440,520]
    proxy=out/"verified-vfr.mp4";forbidden=out/"refused.png";receipts=[];panels=[];refusals={}
    with Kimo(engine) as k:
        k.call("new_project",width=320,height=180,fps=float(RATE),render_quality="current")
        aid=k.call("import_media",path=str(source))["asset_id"]
        tr=k.call("add_track")["track_id"]
        clip=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=record_seconds(START),duration=record_seconds(LENGTH),in_point=IN_MS/1000)["clip_id"]
        baseline=out/"ordinary-source-only.png"
        k.call("render_frame",time=record_seconds(START+5),path=str(baseline),inline="never")
        final_before=export_native(k,out/"original-final")
        m=k.call("proxy_generate_verified_vfr",asset_id=aid,path=str(proxy))["proxy"]["verified_vfr"]
        assert (m["source_time_base_num"],m["source_time_base_den"],m["exclusive_end_tick"])==(1,1000,1000)
        k.call("proxy_set_enabled",enabled=True)
        ordinary=out/"ordinary-verified-binding.png"
        r=k.call("render_frame",time=record_seconds(START+5),path=str(ordinary),inline="never")
        assert r["proxy_assets"]==[] and Image.open(baseline).tobytes()==Image.open(ordinary).tobytes()
        def preview(rf, in_ms, length, tag):
            source_tick=Fraction(in_ms)+Fraction(rf-START,1)/RATE*1000
            out_tick=Fraction(in_ms)+Fraction(length,1)/RATE*1000
            ordinal=bisect_right(pts,source_tick)-1
            path=out/f"{tag}-record-{rf}.png"
            r=k.call("proxy_preview_verified_vfr_clip",clip_id=clip,record_frame=rf,path=str(path))
            assert r["source_query_tick_num"]==str(source_tick.numerator) and r["source_query_tick_den"]==str(source_tick.denominator)
            assert r["clip_source_out_tick_num"]==str(out_tick.numerator) and r["clip_source_out_tick_den"]==str(out_tick.denominator)
            assert r["source_query_tick_floor"]==source_tick.numerator//source_tick.denominator
            assert r["source_ordinal"]==ordinal and r["source_pts"]==pts[ordinal]
            assert r["source_interval_end_exclusive_pts"]==(pts[ordinal+1] if ordinal+1<len(pts) else 1000)
            assert (r["record_rate_num"],r["record_rate_den"],r["clip_record_in_frame"],r["clip_record_out_exclusive_frame"],r["clip_source_in_tick"])==(RATE.numerator,RATE.denominator,START,START+length,in_ms)
            assert r["clip_id"]==clip and r["asset_id"]==aid and r["source_monitor_only"] and not r["timeline_proxy_substitution"]
            expected=raw(source,ordinal);assert Image.open(path).convert("RGBA").tobytes()==expected
            assert r["display_rgba8_sha256"]==hashlib.sha256(expected).hexdigest()
            assert r["original_picture_yuv420p_sha256"]==m["native_yuv420p_frame_sha256"][ordinal]
            receipts.append(r);panels.append((path,f"record {rf} | {float(source_tick):.3f} ms | ordinal {ordinal}"))
            return source_tick,ordinal
        # At 125 the source is 519.833... ms. The wrong nearest-tick
        # method would jump to the next picture at 520 ms.
        for rf in (120,123,124,125,126,137):
            pos,i=preview(rf,IN_MS,LENGTH,"initial")
            if rf==125:assert pos==Fraction(3119,6) and i==11
            if rf==126:assert i==12
        saved=out/"verified-trim.kimo";k.call("save_project",path=str(saved))
        for rf in (START-1,START+LENGTH):
            refusals[f"outside_record_{rf}"]=refuse(k,{"clip_id":clip,"record_frame":rf},"half-open record extent",forbidden)
        k.call("trim_clip",clip_id=clip,in_point=(IN_MS+.5)/1000)
        refusals["off_lattice_in"]=refuse(k,{"clip_id":clip,"record_frame":START},"source in",forbidden)
        k.call("trim_clip",clip_id=clip,in_point=.96)
        refusals["invalid_full_trim"]=refuse(k,{"clip_id":clip,"record_frame":START},"complete source trim",forbidden)
        k.call("load_project",path=str(saved))
        k.call("set_property",clip_id=clip,property="x",value=1)
        refusals["transform"]=refuse(k,{"clip_id":clip,"record_frame":START},"plain forward",forbidden)
        k.call("load_project",path=str(saved))
        # A stale proxy cannot poison ordinary/final original-media output.
        old=proxy.read_bytes();mt=proxy.stat().st_mtime_ns
        try:
            b=bytearray(old);b[-1]^=1;proxy.write_bytes(b);os.utime(proxy,ns=(proxy.stat().st_atime_ns,mt))
            refusals["same_stat_proxy"]=refuse(k,{"clip_id":clip,"record_frame":125},"preview file content identity",forbidden)
            final_after=export_native(k,out/"stale-proxy-final")
            assert [x.read_bytes() for x in final_before]==[x.read_bytes() for x in final_after]
        finally:proxy.write_bytes(old);os.utime(proxy,ns=(proxy.stat().st_atime_ns,mt))
        original=source.read_bytes();mt=source.stat().st_mtime_ns
        try:
            b=bytearray(original);b[-1]^=1;source.write_bytes(b);os.utime(source,ns=(source.stat().st_atime_ns,mt))
            refusals["same_stat_original"]=refuse(k,{"clip_id":clip,"record_frame":125},"original content identity",forbidden)
        finally:source.write_bytes(original);os.utime(source,ns=(source.stat().st_atime_ns,mt))
        # Map forgery leaves files/registered digests untouched but must fail.
        bad=json.loads(saved.read_text());bad["proxies"]["entries"][aid]["verified_vfr"]["presentation_ticks"][12]=521
        wrong=out/"wrong-pts-project.kimo";wrong.write_text(json.dumps(bad));k.call("load_project",path=str(wrong))
        refusals["wrong_persisted_map"]=refuse(k,{"clip_id":clip,"record_frame":125},"packet clock differs",forbidden)
        k.call("load_project",path=str(saved))
        # A new real trim exactly on the later native boundary changes the
        # picture, including after a project save/reopen.
        k.call("trim_clip",clip_id=clip,in_point=.520,duration=record_seconds(10))
        edited=out/"edited-trim.kimo";k.call("save_project",path=str(edited));k.call("load_project",path=str(edited))
        assert preview(START,520,10,"edited")== (Fraction(520),12)
        preview(START+1,520,10,"edited")
    source_rows=hashes(source);proxy_rows=hashes(proxy)
    assert source_rows==proxy_rows and len(source_rows)==24
    assert file_sha(stock)==stock_sha and file_sha(source)==original_sha
    canvas=Image.new("RGB",(320*4,210*2),(20,24,30));draw=ImageDraw.Draw(canvas)
    for j,(path,label) in enumerate(panels):
        x,y=j%4*320,j//4*210;canvas.paste(Image.open(path).convert("RGB"),(x,y));draw.text((x+6,y+185),label,fill="white")
    canvas.save(out/"exact-record-vfr-source-monitor.png")
    report={"engine_sha256":file_sha(Path(engine)),"stock_sha256":stock_sha,"stock_derivative_sha256":original_sha,"proxy_sha256":file_sha(proxy),
            "actual_original_pts_ms":pts,"record_rate":[RATE.numerator,RATE.denominator],"actual_complete_native_picture_bytes":sum(row[1] for row in source_rows),
            "actual_source_monitor_rgba_bytes_compared":len(receipts)*320*180*4,"complete_rgba16_final_pixels_compared":2*320*180,
            "original_only_final_png_hashes":[file_sha(p) for p in final_before],"ordinary_preview_original_exact":True,
            "refusals":refusals,"receipts":receipts,
            "scope":"stock-derived explicitly interpreted SDR; authored trimmed source monitor; not timeline composite or speed claim"}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))


if __name__=="__main__":main()

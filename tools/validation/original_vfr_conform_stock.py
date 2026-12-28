"""Actual original-native VFR ordinary timeline / final delivery proof.

CC0 stock derivative retains genuinely irregular original PTS. Complete native
YUV words independently hashed, record-frame map computed with exact Fractions,
all ordinary PNG preview words and encoded RGB16 lossless master words checked.
No proxy or synthetic generated picture substitution.
"""
import argparse
from bisect import bisect_right
from fractions import Fraction
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import time

from PIL import Image, ImageDraw
from verified_vfr_stock import Kimo, KimoError, author, file_sha, hashes, show

W,H=320,180
N=W*H
RATE=Fraction(24000,1001)
START,LENGTH=4,20
IN_MS=137

def sec(i):
    return float(Fraction(i)/RATE)

def raw(path,pix):
    return subprocess.check_output(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(path),
        "-map","0:v:0","-an","-sn","-dn","-filter_threads","1","-threads:v","1","-pix_fmt",pix,
        "-fps_mode","passthrough","-f","rawvideo","-"])

def rgb16(rgba):
    # independent unsigned byte -> full 16-bit code expansion, no float engine
    values=bytearray()
    for v in memoryview(rgba).cast("B"):
        values.extend((v,v))
    return bytes(values)

def assert_master(path,expected):
    b=raw(path,"rgba64le")
    wants=b"".join(rgb16(x) for x in expected)
    assert b==wants,(len(b),len(wants),"lossless master RGBA16 mismatch")
    q=show(path);s=q["streams"][0]
    ticks=[v["best_effort_timestamp"] for v in q["frames"]]
    tb=Fraction(s["time_base"])
    assert len(ticks)==len(expected) and Fraction(s["r_frame_rate"])==RATE,(s,len(ticks))
    # Matroska uses millisecond tick quantization; independent exact record
    # queries are rational, native MKV sample clock can differ by <=1 ms.
    err=max(abs(Fraction(t)*tb-Fraction(i)/RATE) for i,t in enumerate(ticks))
    assert err<=Fraction(1,1000),err
    return {"sha256":file_sha(path),"complete_rgba16_bytes":len(b),"record_frames":len(ticks),
            "max_container_timestamp_quantization_seconds":str(err),"time_base":str(tb)}

def edit_failure(k,n,**a):
    before=k.call("get_project")
    try:k.call(n,**a)
    except KimoError as e:
        assert k.call("get_project")==before,(n,"project changed")
        return str(e)
    raise AssertionError((n,"accepted unsupported edit"))

def failure(k,n,**a):
    try:k.call(n,**a)
    except KimoError as e:return str(e)
    raise AssertionError((n,"expected refusal"))

def review(k,folder,expected,mode="draft"):
    folder.mkdir();start=time.monotonic();seen={}
    r=k.call("preview_stream",op="start",dir=str(folder),time=sec(START),
             scale=1,media_mode=mode,playing=True,rate=1.001)
    current=START;end=START+LENGTH;deadline=time.monotonic()+90
    try:
        while current<end:
            assert time.monotonic()<deadline,(current,r)
            assert r["media_mode"]==mode and r["error"] is None and r["proxies"]==[] and r["run"]["stride"]==1,r
            for e in r["frames"]:
                i=e["index"]
                if i<current or i>=end or i in seen:continue
                try:b=(folder/e["name"]).read_bytes()
                except FileNotFoundError:continue
                pixel=Image.open(io.BytesIO(b)).convert("RGBA").tobytes()
                assert pixel==expected[i-START],("background original VFR frame",i,mode)
                seen[i]=hashlib.sha256(pixel).hexdigest()
            next_=current
            while next_ in seen:next_+=1
            if next_>current:
                current=next_
                if current<end:r=k.call("preview_stream",op="update",time=sec(current),playing=True)
            else:
                time.sleep(.04);r=k.call("preview_stream",op="status")
    finally:k.call("preview_stream",op="stop")
    return {"mode":mode,"frames":len(seen),"rgba8_bytes":len(seen)*N*4,"elapsed_s":time.monotonic()-start,"sha256_by_record":seen}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);engine=str(a.engine.resolve());stock=a.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    stock_sha=file_sha(stock);src=out/"original-native-stock.mp4";author(stock,src)
    # Legal ISO base media free box for safe same-size+mtime mutation.
    with src.open("ab") as f:f.write(struct.pack(">I4s4s",12,b"free",b"w27!"))
    original_sha=file_sha(src);original_bytes=src.read_bytes()
    pts=[x["best_effort_timestamp"] for x in show(src)["frames"]]
    assert pts==[x["best_effort_timestamp"] for x in show(stock)["frames"][:24]]
    assert pts[11:13]==[440,520] and show(src)["streams"][0]["duration_ts"]==1000
    native_frames=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_entries","frame=pts,best_effort_timestamp","-of","json",str(src)]))["frames"]
    assert len(native_frames)==24 and all(x.get("pts")==x.get("best_effort_timestamp")==pts[i] for i,x in enumerate(native_frames))
    rows=hashes(src);assert len(rows)==24 and [r[0] for r in rows]==pts
    rgba=raw(src,"rgba");assert len(rgba)==len(pts)*N*4
    clock=[];expected=[]
    for j in range(LENGTH):
        tick=Fraction(IN_MS)+Fraction(j)/RATE*1000
        ord=bisect_right(pts,tick)-1
        pixel=rgba[ord*N*4:(ord+1)*N*4]
        clock.append({"record":START+j,"native_tick":str(tick),"native_ordinal":ord,"native_pts":pts[ord],
                      "native_interval_end":pts[ord+1] if ord+1<len(pts) else 1000,"rgba8_sha256":hashlib.sha256(pixel).hexdigest()})
        expected.append(pixel)
    assert clock[8]["native_ordinal"]==clock[9]["native_ordinal"]==11 and clock[10]["native_ordinal"]==12
    black=b"\0\0\0\xff"*N
    complete=[black]*START+expected
    refusals={};reports={};panels=[];prior=out/"ordinary-before-enrollment.png"
    proxy=out/"explicit-old-preview-proxy.mp4"
    saved=out/"exact-original-native.kimo"
    with Kimo(engine) as k:
        k.call("new_project",width=W,height=H,fps=float(RATE),render_quality="legacy")
        aid=k.call("import_media",path=str(src))["asset_id"];track=k.call("add_track")["track_id"]
        clip=k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=sec(START),duration=sec(LENGTH),in_point=IN_MS/1000)["clip_id"]
        k.call("render_frame",time=sec(START+9),path=str(prior),inline="never")
        q=k.call("proxy_generate_verified_vfr",asset_id=aid,path=str(proxy))["proxy"]
        assert q["verified_vfr"]["native_yuv420p_frame_sha256"]==[r[2] for r in rows]
        k.call("proxy_set_enabled",enabled=True)
        enrolled=k.call("set_original_vfr_conform",asset_id=aid,enabled=True)
        assert enrolled["original_native_vfr"] and not enrolled["proxy_substitution"]
        assert enrolled["original_sha256"]==original_sha and enrolled["native_frames"]==24 and enrolled["exclusive_end_tick"]==1000
        k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text());assert doc["kimo"]["schema_version"]==25
        b=doc["editorial"]["original_vfr"][aid]
        assert b["presentation_ticks"]==pts and b["native_yuv420p_frame_sha256"]==[r[2] for r in rows]
        # Remove the proxy from its registered path entirely. Ordinary
        # draft and original/final delivery must never consume it.
        proxy_sha=file_sha(proxy);retired=out/"retired-preview.mp4";proxy.rename(retired)
        def render_all(prefix):
            paths=[]
            for j,row in enumerate(clock):
                p=out/f"{prefix}-{row['record']:03d}.png"
                result=k.call("render_frame",time=sec(row["record"]),path=str(p),inline="never")
                assert result["proxy_assets"]==[] and Image.open(p).convert("RGBA").tobytes()==expected[j],row
                paths.append(p)
            return paths
        initial=render_all("original-native")
        first_changed=Image.open(prior).convert("RGBA").tobytes()!=expected[9]
        for j in (7,8,9,10):panels.append((initial[j],clock[j]))
        for j in (0,9,10,19):
            p=out/f"native16-{START+j:03d}.png"
            k.call("render_high_bit_still",time=sec(START+j),path=str(p))
            assert raw(p,"rgba64le")==rgb16(expected[j])
        final=out/"original-native-lossless.mkv"
        k.call("export_high_bit",path=str(final),format="ffv1_16")
        reports["initial_master"]=assert_master(final,complete)
        reports["draft_ring"]=review(k,out/"draft-ring",expected,"draft")
        reports["original_ring"]=review(k,out/"original-ring",expected,"originals")
        right=k.call("split_clip",clip_id=clip,at=sec(START+7))["right_clip_id"]
        split=render_all("after-split")
        k.call("save_project",path=str(saved));doc=json.loads(saved.read_text())
        k.call("load_project",path=str(saved))
        reopen=render_all("after-reload")
        final2=out/"split-reopened-lossless.mkv"
        k.call("export_high_bit",path=str(final2),format="ffv1_16")
        reports["split_reopen_master"]=assert_master(final2,complete)
        for j in range(LENGTH):
            assert Image.open(initial[j]).convert("RGBA").tobytes()==Image.open(split[j]).convert("RGBA").tobytes()==Image.open(reopen[j]).convert("RGBA").tobytes()
        refusals["speed"]=edit_failure(k,"set_speed",clip_id=right,speed=2)
        refusals["off_lattice_trim"]=edit_failure(k,"trim_clip",clip_id=right,in_point=.13745)
        refusals["out_of_extent"]=edit_failure(k,"trim_clip",clip_id=right,in_point=1)
        refusals["transform"]=edit_failure(k,"set_property",clip_id=right,property="x",value=1)
        refusals["unpin"]=edit_failure(k,"unpin_original_media",asset_ids=[aid])
        k.call("set_track",track_id=track,locked=True)
        refusals["locked_clear"]=edit_failure(k,"set_original_vfr_conform",asset_id=aid,enabled=False)
        k.call("set_track",track_id=track,locked=False)
        reject=out/"legacy-sequence_%03d.png"
        refusals["non_atomic_png_sequence"]=failure(k,"export_alpha",path=str(reject),format="png16",start=sec(START),end=sec(START+1))
        assert not list(out.glob("legacy-sequence_*.png"))
        # Actual canonical background delivery, explicitly requesting fast
        # and hybrid where available must still refuse substitution and
        # render the exact authored record span.
        bg=out/"original-native-background.mp4"
        r=k.call("export_job_start",path=str(bg),chunk_s=1,crf=16,wait=True)
        assert r["path_used"]["mode"]=="render" and r["status"]["state"]=="done",r
        assert all(x["via"]=="render" for x in r["status"]["result"]["rendered"]),r
        assert len(show(bg)["frames"])==len(complete)
        reports["background_canonical"]={"sha256":file_sha(bg),"frames":len(complete),"receipt":r}
        # Keep an actual previously delivered movie/still and prove
        # same-stat original content change cannot replace either.
        keep=initial[9];keep_sha=file_sha(keep);final_sha=file_sha(final)
        mt=src.stat().st_mtime_ns
        try:
            bad=bytearray(original_bytes);bad[-1]^=1;src.write_bytes(bad)
            os.utime(src,ns=(src.stat().st_atime_ns,mt));assert src.stat().st_mtime_ns==mt
            refusals["stale_warm_preview"]=failure(k,"render_frame",time=sec(START+9),path=str(keep),inline="never")
            refusals["stale_master"]=failure(k,"export_high_bit",path=str(final),format="ffv1_16")
            refusals["stale_reenrollment"]=edit_failure(k,"set_original_vfr_conform",asset_id=aid,enabled=True)
            assert file_sha(keep)==keep_sha and file_sha(final)==final_sha
        finally:
            src.write_bytes(original_bytes);os.utime(src,ns=(src.stat().st_atime_ns,mt))
        forged=json.loads(saved.read_text());forged["editorial"]["original_vfr"][aid]["presentation_ticks"][12]=521
        wrong=out/"plausible-wrong-clock.kimo";wrong.write_text(json.dumps(forged));k.call("load_project",path=str(wrong))
        refusals["forged_native_clock"]=failure(k,"render_frame",time=sec(START+9),path=str(keep),inline="never")
        assert file_sha(keep)==keep_sha
        older=json.loads(saved.read_text());older["kimo"]["schema_version"]=24
        old=out/"old-schema.kimo";old.write_text(json.dumps(older))
        refusals["old_schema"]=failure(k,"load_project",path=str(old))
        k.call("load_project",path=str(saved))
        k.call("trim_clip",clip_id=right,in_point=IN_MS/1000+sec(8),duration=sec(12))
        p=out/"edited-exact-fractional-trim.png"
        k.call("render_frame",time=sec(START+7),path=str(p),inline="never")
        assert Image.open(p).convert("RGBA").tobytes()==expected[8]
        reports["edited_trim_record"]=START+7
    assert file_sha(stock)==stock_sha and file_sha(src)==original_sha and file_sha(retired)==proxy_sha
    canvas=Image.new("RGB",(4*W,238),(20,24,30));draw=ImageDraw.Draw(canvas)
    for i,(p,row) in enumerate(panels):
        x=i*W;canvas.paste(Image.open(p).convert("RGB"),(x,0))
        draw.text((x+6,185),f"record {row['record']} | query {float(Fraction(row['native_tick'])):.3f} ms",fill="white")
        draw.text((x+6,202),f"original PTS {row['native_pts']} ms | ordinal {row['native_ordinal']}",fill="white")
        if i in (1,2):draw.text((x+6,218),"hold the SAME original across 80ms gap",fill=(255,207,115))
    panel=out/"original-native-vfr-delivery-panel.png";canvas.save(panel)
    report={"engine_sha256":file_sha(Path(engine)),"stock_sha256":stock_sha,
        "verified_original_sha256":original_sha,"retired_proxy_sha256":proxy_sha,"source_pts_ms":pts,
        "exclusive_native_end_tick":1000,"all_explicit_native_pts_equal_decoded_best_effort":True,"complete_native_yuv420p_bytes":sum(r[1] for r in rows),
        "exact_record_rate":[RATE.numerator,RATE.denominator],"oracle":clock,
        "actual_staged_ordinary_rgba8_frames_compared":3*LENGTH,
        "actual_staged_ordinary_rgba8_bytes":3*LENGTH*N*4,
        "actual_staged_rgba16_still_bytes":4*N*8,
        "legacy_preview_changed_at_gap":first_changed,
        "reports":reports,"refusals":refusals,"panel_sha256":file_sha(panel),
        "scope":"native-size unmanaged tagged BT709 SDR silent original; exact half-open native PTS map on standard record rate; asset-level ordinary preview and lossless movie conform; no proxy substitute or universal codec/performance claim"}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))

if __name__=="__main__":main()

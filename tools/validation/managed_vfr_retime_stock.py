"""Exact native original VFR varispeed proof, independent source Fraction and SDK oracle.

A canonical forward rational changes only the native presentation query. The
proof starts with actual decoded YUV bytes. Every rendered RGBA word is checked
after the independent signed-linear reconstruction and optional W29 creative
grade/translation/coverage, including exact holds across fractional boundaries.
"""
import argparse
from bisect import bisect_right
from copy import deepcopy
from fractions import Fraction
import hashlib
import json
import math
import os
from pathlib import Path

from managed_native_vfr_stock import RATE, START, sec, settings, expected, inventory, rec709_native, append_padding, make_synthetic
from managed_vfr_creative_stock import GRADE, prop, sequence, compare, pixels, oracle, checked_refusal
from verified_vfr_stock import Kimo, KimoError, author, file_sha, show
import OpenEXR as exr

def map_clock(source_tick, count, speed, pts, end):
    step=1000*speed/RATE
    t=[Fraction(source_tick)+n*step for n in range(count)]
    out=Fraction(source_tick)+count*step
    assert out<=end
    ordinal=[bisect_right(pts,x)-1 for x in t]
    assert all(0<=j<len(pts) and pts[j]<=x<(pts[j+1] if j+1<len(pts) else end)
               for x,j in zip(t,ordinal))
    return t,out,ordinal

def prep(src,w,h,gamut,pts):
    native,rows,ticks=inventory(src,w,h);assert ticks==pts
    n=w*h*3//2
    frames=[expected(rec709_native(native[i*n:(i+1)*n],w,h),gamut) for i in range(len(pts))]
    return native,rows,frames

def assign_grade(k,clip,dx,dy,opacity):
    for key,value in [("x",dx),("y",dy),("opacity",opacity)]:
        prop(k,clip,key,value)
    k.call("add_managed_linear_effect",clip_id=clip,kind="linear_grade",params=GRADE)

def case(engine, src,w,h,folder,pts,end,rows,frames,gamut,source_tick,length,speed,dx,dy,opacity,negative=False,baseline=False):
    folder.mkdir()
    t,out,ords=map_clock(source_tick,length,speed,pts,end)
    r={"rate_num":speed.numerator,"rate_den":speed.denominator,"record_count":length,
       "native_queries_ticks":[str(x) for x in t],"native_ordinals":ords,"source_out_exclusive_tick":str(out),
       "native_pts":pts,"original_sha256":file_sha(src),"gamut":gamut,"translation":[dx,dy],"opacity":opacity}
    with Kimo(str(engine)) as k:
        k.call("new_project",width=w,height=h,fps=float(RATE),render_quality="current")
        k.call("project_set",auto_motion_blur=0)
        asset=k.call("import_media",path=str(src))["asset_id"]
        track=k.call("add_track")["track_id"]
        clip=k.call("add_clip",track_id=track,source_type="media",asset_id=asset,start=sec(START),duration=sec(1),
                    in_point=float(Fraction(source_tick)/1000))["clip_id"]
        k.call("set_color_pipeline",settings=settings(gamut))
        enroll=k.call("set_original_vfr_conform",asset_id=asset,enabled=True)
        assert enroll["original_sha256"]==r["original_sha256"] and enroll["native_frames"]==len(pts)
        if baseline:
            r["W29_refusal"]=checked_refusal(k,"set_speed","plain forward",clip_id=clip,speed=float(speed))
            return r
        k.call("set_speed",clip_id=clip,speed=float(speed))
        k.call("trim_clip",clip_id=clip,duration=sec(length))
        before=k.call("get_project")
        binding=before["editorial"]["original_vfr"][asset]
        assert binding["presentation_ticks"]==pts and binding["native_yuv420p_frame_sha256"]==[a[2] for a in rows]
        assign_grade(k,clip,dx,dy,opacity)
        r["associated"]=sequence(k,folder/"associated",gamut,"associated",START,length,frames,ords,dx,dy,opacity)
        r["straight"]=sequence(k,folder/"straight",gamut,"straight",START,length,frames,ords,dx,dy,opacity)
        # Same retained session and same original: prove an alternate valid rate
        # doesn't play a previously prepared record slot or change source color.
        rf=START+min(8,length-1)
        alternate=Fraction(1,2)
        k.call("set_speed",clip_id=clip,speed=float(alternate))
        _,_,new_ords=map_clock(source_tick,length,alternate,pts,end)
        r["alternate_clock"]=sequence(k,folder/"alternate-warm-clock",gamut,"associated",rf,1,frames,new_ords,dx,dy,opacity)
        assert new_ords[rf-START]!=ords[rf-START]
        k.call("set_speed",clip_id=clip,speed=float(speed))
        # Warm absolute trim to another valid source origin and return.
        # A native source tick (not an arbitrary fractional decimal) remains on every admitted lattice.
        trim_tick=source_tick-1
        k.call("trim_clip",clip_id=clip,in_point=float(Fraction(trim_tick)/1000))
        _,_,trim_ords=map_clock(trim_tick,length,speed,pts,end)
        r["absolute_trim"]=sequence(k,folder/"trimmed-warm-source",gamut,"associated",rf,1,frames,trim_ords,dx,dy,opacity)
        k.call("trim_clip",clip_id=clip,in_point=float(Fraction(source_tick)/1000))
        errors={}
        if negative:
            errors["noncanonical_rate"]=checked_refusal(k,"set_speed","canonical forward rational",clip_id=clip,speed=math.nextafter(float(speed),math.inf))
            errors["off_ratio_bound"]=checked_refusal(k,"set_speed","canonical forward rational",clip_id=clip,speed=.2)
            errors["source_overrun"]=checked_refusal(k,"trim_clip","exclusive native extent",clip_id=clip,duration=sec(200))
            errors["fractional_duration"]=checked_refusal(k,"trim_clip","exact authored",clip_id=clip,duration=sec(length)+.001)
            errors["off_clock_source"]=checked_refusal(k,"trim_clip","exact authored",clip_id=clip,in_point=.137456789123)
            errors["off_record_cut"]=checked_refusal(k,"split_clip","exact authored",clip_id=clip,at=sec(START+1)+.001)
            errors["reverse"]=checked_refusal(k,"set_time_mode","plain forward",clip_id=clip,mode="reverse")
            errors["freeze"]=checked_refusal(k,"freeze_frame","frozen retime",clip_id=clip,at=sec(START+1),hold_from_here=True)
            errors["speed_curve"]=checked_refusal(k,"set_speed_ramp","plain forward",clip_id=clip,keys=[[0,.5],[.1,.75]])
            errors["flow"]=checked_refusal(k,"set_time_remap","plain forward",clip_id=clip,keys=[[0,0],[.1,.2]],frame_blend="optical_flow")
            errors["compound_razor"]=checked_refusal(k,"split_all_at","compound/relative",at=sec(START+1))
            errors["compound_insert"]=checked_refusal(k,"insert_gap","compound/relative",track_id=track,at=sec(START+1),duration=sec(1))
            errors["relative_ripple"]=checked_refusal(k,"ripple_trim","compound/relative",clip_id=clip,edge="head",delta=sec(1))
            errors["relative_slip"]=checked_refusal(k,"slip_clip","compound/relative",clip_id=clip,delta=sec(1))
        # Split at a fractional native phase, then split the right-hand cut again.
        # Its original PTS map remains byte-identical, and record-grid origin never resets.
        a=1 if speed==Fraction(1000,1001) else 3
        right=k.call("split_clip",clip_id=clip,at=sec(START+a))["right_clip_id"]
        b=min(length-1,a+4)
        right2=k.call("split_clip",clip_id=right,at=sec(START+b))["right_clip_id"]
        saved=folder/"retime-splits.kimo";k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text())
        assert doc["kimo"]["schema_version"]==28
        children={c["id"]:c for c in doc["tracks"][0]["clips"]}
        assert doc["editorial"]["original_vfr"][asset]==binding
        for cid,n in [(clip,0),(right,a),(right2,b)]:
            c=children[cid]
            assert c["speed"]==float(speed)
            assert abs(c["in_point"]-float(t[n]/1000))<=2*math.ulp(float(t[n]/1000))
        k.call("load_project",path=str(saved))
        r["split_reopen"]=sequence(k,folder/"split-reopen",gamut,"associated",START,length,frames,ords,dx,dy,opacity)
        assert [v["rgba_sha256"] for v in r["split_reopen"]]==[v["rgba_sha256"] for v in r["associated"]]
        if negative:
            old=deepcopy(doc);old["kimo"]["schema_version"]=27
            oldfile=folder/"schema27.kimo";oldfile.write_text(json.dumps(old))
            errors["schema27"]=checked_refusal(k,"load_project","schema_version 28",path=str(oldfile))
            # A valid render already exists; stale same-size/same-time input
            # must not publish a still or staged image-sequence directory.
            dst=folder/"previous-master.exr";k.call("render_float_exr",time=sec(rf),path=str(dst))
            prior=file_sha(dst);orig=src.read_bytes();st=src.stat()
            try:
                changed=bytearray(orig);changed[-1]^=1;src.write_bytes(changed)
                os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
                assert src.stat().st_size==st.st_size and src.stat().st_mtime_ns==st.st_mtime_ns
                errors["stale_still"]=checked_refusal(k,"render_float_exr","changed",time=sec(rf),path=str(dst))
                failed=folder/"unpublished-stale-sequence"
                errors["stale_sequence"]=checked_refusal(k,"export_scene_linear_exr_sequence","changed",dest_dir=str(failed),start_frame=rf,frame_count=1,alpha_mode="associated")
                assert file_sha(dst)==prior and not failed.exists()
            finally:
                src.write_bytes(orig);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
        r["refusals"]=errors
        assert file_sha(src)==r["original_sha256"]
    return r

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    ap.add_argument("--baseline-refusal-only",action="store_true")
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);engine=a.engine.resolve();stock=a.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    real=out/"reviewed-real-stock.mp4";author(stock,real);append_padding(real)
    synthetic=out/"signed-native-stock-adversary.mp4";make_synthetic(synthetic,96,64);append_padding(synthetic)
    real_pts=[x["best_effort_timestamp"] for x in show(stock)["frames"][:24]]
    synth_pts=[i*40 for i in range(30) if i not in (4,12)]
    assert real_pts[11:13]==[440,520]
    rn,rr,rf=prep(real,320,180,0,real_pts)
    sn,sr,sf=prep(synthetic,96,64,3,synth_pts)
    receipt={"engine_sha256":file_sha(engine),"openexr_sdk":exr.__version__,"CC0_stock_sha256":file_sha(stock),
             "native_source_frames":len(rr)+len(sr),"native_YUV_bytes":len(rn)+len(sn),"baseline_refusal_only":a.baseline_refusal_only}
    args0=(engine,real,320,180);args1=(engine,synthetic,96,64)
    receipt["broadcast_exact_gap"]=case(*args0,out/"broadcast-exact-gap",real_pts,1000,rr,rf,0,400,15,Fraction(960,1001),17,-11,.375,True,a.baseline_refusal_only)
    receipt["fraction_before_boundary"]=case(*args0,out/"fraction-before-boundary",real_pts,1000,rr,rf,0,398,12,Fraction(1000,1001),-17,11,.75,False,a.baseline_refusal_only)
    receipt["slow_synthetic"]=case(*args1,out/"slow-synthetic",synth_pts,1200,sr,sf,3,123,28,Fraction(1,3),-13,7,.625,True,a.baseline_refusal_only)
    receipt["fast_synthetic"]=case(*args1,out/"fast-synthetic",synth_pts,1200,sr,sf,3,123,16,Fraction(3,2),13,-7,.5,False,a.baseline_refusal_only)
    exact=receipt["broadcast_exact_gap"];assert exact["source_out_exclusive_tick"]=="1000" and exact["native_ordinals"][:4]==[10,11,11,12]
    frac=receipt["fraction_before_boundary"];assert frac["native_queries_ticks"][1]=="1319/3" and frac["native_ordinals"][:3]==[9,10,11]
    (out/"proof.json").write_text(json.dumps(receipt,indent=2));print("proof SHA256",file_sha(out/"proof.json"))
if __name__=="__main__":main()

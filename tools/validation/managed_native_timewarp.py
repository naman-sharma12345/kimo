"""Independent exact native-VFR timewarp proof on real CC0 mixed camera derivatives.

Timing oracle is Python Fraction over explicitly authored native source
presentation ticks, not guessed FPS, generic decoder re-timing or engine
metadata. Physical source pictures use prior independent working-linear and
aperture oracles; actual timeline outputs are read by ASWF OpenEXR SDK.
"""
import argparse
from bisect import bisect_right
from copy import deepcopy
from fractions import Fraction
import json
import os
from pathlib import Path
import subprocess

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw

from managed_native_aperture import (
    CANVAS, GRADE, MT_SHA, STOCK_SHA, create_fixtures, frame_oracle, creative, check,
)
from managed_native_scene_hlg import HLG, P420, P422, PTS, cut_project, binding_wire, digest, encode, synth, make_authored, make_synthetic
from managed_native_vfr_stock import ACESCG, REC709, RATE, START, matrix, sec, settings
from managed_vfr_creative_stock import checked_refusal, pixels, prop
from verified_vfr_stock import Kimo, file_sha

COUNT=20
MAPS=[
    (4,[(0,492),(3,1042),(5,1042),(9,321),(12,1683),(14,1901),(16,2080),(18,2080),(20,1600)]),
    (4,[(0,492),(3,1042),(5,1042),(9,321),(12,1683),(14,1901),(16,2080),(18,2080),(20,1600)]),
    # Source begins within final native interval, then reverses, holds,
    # changes direction and reaches source exclusive end only as unsampled
    # terminal boundary. No output frame seeks at exclusive end.
    (1,[(0,1199),(4,1000),(6,1000),(10,520),(12,520),(16,120),(20,1200)]),
]


def keys_json(keys):
    return [dict(record_frame=rf,source_tick_num=tick) for rf,tick in keys]


def ledger(den,keys):
    query=[]
    for j in range(keys[-1][0]):
        i=bisect_right([k[0] for k in keys],j)-1
        a,x=keys[i];b,y=keys[i+1]
        t=Fraction(x,den)+Fraction(j-a,b-a)*Fraction(y-x,den)
        assert 0<=t<1200
        query.append((t,bisect_right(PTS,t)-1))
    return query


def opts(source):
    return {"reformat":source[-1],**({"source_color":HLG} if source[-2] else {})}


def set_map(k,clip,den,keys):
    send=keys_json(keys)
    for kf in send:
        if kf["source_tick_num"]>100_000_000:
            kf["source_tick_num"]=str(kf["source_tick_num"])
    return k.call("set_original_vfr_timewarp",clip_id=clip,enabled=True,tick_den=den,keys=send)


def sequence(k,folder,gamut,sources,maps,mode="associated",edited=False,limit=None,first=START,record_offset=0):
    # The ledger is independent of the clip record windows used in timeline;
    # e.g. split child p0 uses the original full source map at retained frame.
    ref=[]
    for i,(den,keys) in enumerate(maps):
        ref.extend((i,j,t,ordinal) for j,(t,ordinal) in enumerate(ledger(den,keys)))
    ref=ref[record_offset:None if limit is None else record_offset+limit]
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(folder),start_frame=first,
        frame_count=len(ref),alpha_mode=mode)
    mf=folder/"manifest.json";assert r["manifest_sha256"]==file_sha(mf)
    m=json.loads(mf.read_text())
    assert m["working_domain"]=="scene_linear" and not m["output_transform_applied"]
    assert len(m["frames"])==len(ref)
    rows=[]
    memo={}
    for local,(item,(i,j,t,ord_)) in enumerate(zip(m["frames"],ref,strict=True)):
        p=folder/item["file"];rf=first+local
        assert item["frame"]==rf and item["sha256"]==file_sha(p)
        got=pixels(p,gamut,mode,rf)
        # Repeated source ordinals may appear before and again after a
        # direction reversal. Every one must reproduce the same actual
        # source picture, including all signed values and apertures.
        cache=(i,ord_)
        if cache not in memo:
            want=frame_oracle(sources[i],ord_,gamut)
            if edited and i==1:want=creative(want,3,-2,.75,mode)
            memo[cache]=want
        rows.append(dict(record=rf,source=i,full_curve_record=j,native_source_tick=str(t),native_ordinal=ord_,
            **check(got,memo[cache],f"{folder.name} source {i} curve frame {j}")))
    hashes={}
    for row in rows:
        key=(row["source"],row["native_ordinal"])
        if key in hashes:assert row["rgba_sha256"]==hashes[key],("inconsistent replay",key)
        hashes[key]=row["rgba_sha256"]
    return rows


def run(engine,out,sources):
    report={}
    with Kimo(str(engine)) as k:
        k.call("new_project",width=CANVAS[0],height=CANVAS[1],fps=float(RATE),render_quality="current")
        k.call("project_set",auto_motion_blur=0)
        k.call("set_color_pipeline",settings=settings(0))
        tr=k.call("add_track")["track_id"]
        ids=[];clips=[];bindings={}
        for i,source in enumerate(sources):
            path,pf,w,h,raw,is_hlg,profile=source
            aid=k.call("import_media",path=str(path))["asset_id"]
            clip=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START+i*COUNT),
                duration=sec(COUNT),in_point=.123)["clip_id"]
            den,keys=MAPS[i]
            if i==0:
                report["unreviewed_refusal"]=checked_refusal(k,"set_original_vfr_timewarp","reviewed original-native VFR binding",
                    clip_id=clip,enabled=True,tick_den=den,keys=keys_json(keys))
            k.call("set_original_vfr_conform",asset_id=aid,enabled=True,**opts(source))
            binding=k.call("get_project")["editorial"]["original_vfr"][aid]
            native_field="native_10bit_yuv_frame_sha256" if is_hlg else "native_yuv420p_frame_sha256"
            assert binding[native_field]==list(map(digest,raw)) and binding["original_sha256"]==file_sha(path)
            assert binding["presentation_ticks"]==PTS and binding["exclusive_end_tick"]==1200
            receipt=set_map(k,clip,den,keys)
            want=ledger(den,keys)
            assert receipt["record_frames"]==COUNT and receipt["frame_interpolation"] is False
            assert receipt["first_native_ordinal"]==want[0][1] and receipt["last_native_ordinal"]==want[-1][1]
            assert receipt["timewarp"]["window_start"]==0 and receipt["timewarp"]["window_count"]==COUNT
            assert k.call("get_project")["editorial"]["original_vfr"][aid]==binding
            # Explicit source control remains pinned across map creation.
            ids.append(aid);clips.append(clip);bindings[aid]=binding
        report["rec709"]=sequence(k,out/"rec709",0,sources,MAPS)
        # Re-review a changed map without changing source binding. This
        # exercises changed warm signatures before reinstating the original.
        altered=deepcopy(MAPS)
        altered[0][1][1]=(3,803)
        set_map(k,clips[0],*altered[0])
        changed=sequence(k,out/"changed-map",0,sources,altered,limit=COUNT)
        assert [v["rgba_sha256"] for v in changed]!=[v["rgba_sha256"] for v in report["rec709"][:COUNT]]
        report["changed_map"]=changed
        assert k.call("get_project")["editorial"]["original_vfr"]==bindings
        # Actual public-tool admission of a valid exact fraction beyond the
        # default numeric sandbox magnitude: send decimal strings and verify
        # canonical stored i64 numerators plus complete original pictures.
        wide=deepcopy(MAPS)
        wide[0]=(1000000,[(0,492000001),(20,640000003)])
        receipt=set_map(k,clips[0],*wide[0])
        assert receipt["timewarp"]["keys"]==keys_json(wide[0][1])
        report["wide_rational_transport"]=sequence(k,out/"wide-rational",0,sources,wide,limit=COUNT)
        assert len(set(r["native_ordinal"] for r in report["wide_rational_transport"]))>=3
        assert k.call("get_project")["editorial"]["original_vfr"]==bindings
        set_map(k,clips[0],*MAPS[0])
        k.call("set_color_pipeline",settings=settings(3))
        for name,v in [("x",3),("y",-2),("opacity",.75)]:prop(k,clips[1],name,v)
        k.call("add_managed_linear_effect",clip_id=clips[1],kind="linear_grade",params=GRADE)
        report["edited_before_split"]=sequence(k,out/"edited-before-split",3,sources,MAPS,edited=True)
        split_local=[7,15,11];right=[]
        for i,c in enumerate(clips):
            right.append(k.call("split_clip",clip_id=c,at=sec(START+i*COUNT+split_local[i]))["right_clip_id"])
        saved=out/"warped-split.kimo";k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text());assert doc["kimo"]["schema_version"]==32
        assert doc["editorial"]["original_vfr"]==bindings
        by_id={c["id"]:c for t in doc["tracks"] for c in t["clips"]}
        for i,(l,r) in enumerate(zip(clips,right,strict=True)):
            lm,rm=by_id[l]["native_vfr_timewarp"],by_id[r]["native_vfr_timewarp"]
            assert (lm["window_start"],lm["window_count"],rm["window_start"],rm["window_count"])==(0,split_local[i],split_local[i],COUNT-split_local[i])
            assert lm["keys"]==rm["keys"]==keys_json(MAPS[i][1]) and lm["tick_den"]==rm["tick_den"]==MAPS[i][0]
        k.call("load_project",path=str(saved))
        report["split_reopened"]=sequence(k,out/"split-reopened",3,sources,MAPS,edited=True)
        assert [x["rgba_sha256"] for x in report["split_reopened"]]==[x["rgba_sha256"] for x in report["edited_before_split"]]
        k.call("trim_clip",clip_id=right[-1],duration=sec(6))
        report["trimmed"]=sequence(k,out/"trimmed",3,sources,MAPS,edited=True,limit=3*COUNT-3)
        assert [x["rgba_sha256"] for x in report["trimmed"]]==[x["rgba_sha256"] for x in report["split_reopened"][:-3]]
        # The same retained window can extend back to the authored terminal.
        k.call("trim_clip",clip_id=right[-1],duration=sec(COUNT-split_local[-1]))
        report["extended"]=sequence(k,out/"extended",3,sources,MAPS,edited=True)
        assert [x["rgba_sha256"] for x in report["extended"]]==[x["rgba_sha256"] for x in report["split_reopened"]]
        # Exact record-grid move retains the same full-curve local window.
        k.call("move_clip",clip_id=right[-1],start=sec(START+3*COUNT+10))
        report["moved"]=sequence(k,out/"moved",3,sources,MAPS,edited=True,
            first=START+3*COUNT+10,record_offset=2*COUNT+split_local[-1],limit=COUNT-split_local[-1])
        assert [x["rgba_sha256"] for x in report["moved"]]==[x["rgba_sha256"] for x in report["split_reopened"][2*COUNT+split_local[-1]:]]
        k.call("load_project",path=str(saved))
        refuse=report["refusals"]={}
        # Replace a complete unbroken 7-frame left window using malformed
        # key candidates. Failures must be actual timing validation.
        small=clips[0];base=dict(clip_id=small,enabled=True)
        for name,den,keys,reason in [
            ("duplicate_key",1,[(0,120),(3,200),(3,210),(7,320)],"strictly increasing"),
            ("interior_end",1,[(0,120),(3,1200),(7,320)],"half-open"),
            ("terminal_key",1,[(0,120),(8,200)],"final key"),
            ("nonreduced",4,[(0,480),(7,800)],"globally reduced"),
            ("over_rate",1,[(0,0),(1,1199),(7,1199)],"16x"),
        ]:
            refuse[name]=checked_refusal(k,"set_original_vfr_timewarp",reason,**base,tick_den=den,keys=keys_json(keys))
        for name,text,reason in [
            ("leading_zero_tick","0492000001","canonical unsigned decimal string"),
            ("exponent_tick","4.92e8","canonical unsigned decimal string"),
            ("unsafe_tick","9007199254740992","outside safe integer range"),
        ]:
            refuse[name]=checked_refusal(k,"set_original_vfr_timewarp",reason,**base,tick_den=1000000,
                keys=[{"record_frame":0,"source_tick_num":text},{"record_frame":7,"source_tick_num":"640000003"}])
        refuse["unknown_argument"]=checked_refusal(k,"set_original_vfr_timewarp","unknown native timewarp argument",
            clip_id=small,enabled=False,native_in_tick="120",unreviewed=True)
        refuse["generic_source_trim"]=checked_refusal(k,"trim_clip","absolute source-tick curve",clip_id=right[0],in_point=.5)
        refuse["beyond_curve"]=checked_refusal(k,"trim_clip","exceeds",clip_id=right[0],duration=sec(COUNT-split_local[0]+1))
        refuse["generic_speed"]=checked_refusal(k,"set_speed","neutral legacy clock",clip_id=right[0],speed=.5)
        refuse["generic_reverse"]=checked_refusal(k,"set_time_mode","plain forward",clip_id=right[0],mode="reverse")
        refuse["remove_binding"]=checked_refusal(k,"set_original_vfr_conform","native timewarp requires",asset_id=ids[0],enabled=False)
        refuse["clear_without_phase"]=checked_refusal(k,"set_original_vfr_timewarp","explicit integer native_in_tick",clip_id=right[0],enabled=False)
        k.call("set_track",track_id=tr,locked=True)
        refuse["locked"]=checked_refusal(k,"set_original_vfr_timewarp","locked",clip_id=right[0],enabled=False,native_in_tick=120)
        k.call("set_track",track_id=tr,locked=False)
        for name in ("old_schema","forged_source","forged_window"):
            bad=deepcopy(doc)
            c=bad["tracks"][0]["clips"][0]["native_vfr_timewarp"]
            if name=="old_schema":bad["kimo"]["schema_version"]=31
            elif name=="forged_source":c["asset_id"]=ids[1]
            else:c["window_count"]+=1
            f=out/(name+".kimo");f.write_text(json.dumps(bad))
            refuse[name]=checked_refusal(k,"load_project",{"old_schema":"schema_version 32","forged_source":"source identity","forged_window":"window conflicts"}[name],path=str(f))
        bad=deepcopy(doc);bad["editorial"]["original_vfr"][ids[0]]["presentation_ticks"][1]+=1
        f=out/"forged-native-clock.kimo";f.write_text(json.dumps(bad));k.call("load_project",path=str(f))
        prior=out/"existing-master.exr";prior.write_bytes(b"prior master")
        refuse["forged_clock"]=checked_refusal(k,"render_float_exr","persisted original-native VFR map differs",time=sec(START),path=str(prior))
        assert prior.read_bytes()==b"prior master"
        k.call("load_project",path=str(saved))
        p=sources[0][0];old=p.read_bytes();st=p.stat();changed=bytearray(old);changed[-1]^=1
        try:
            p.write_bytes(changed);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
            refuse["same_stat_master"]=checked_refusal(k,"render_float_exr","changed",time=sec(START),path=str(prior))
            refuse["same_stat_sequence"]=checked_refusal(k,"export_scene_linear_exr_sequence","changed",
                dest_dir=str(out/"unpublished"),start_frame=START,frame_count=1,alpha_mode="associated")
            assert not (out/"unpublished").exists() and prior.read_bytes()==b"prior master"
        finally:
            p.write_bytes(old);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
        # Clearing explicit phase restores ordinary verified original-native
        # conform without changing the underlying W33 aperture or source pin.
        k.call("set_original_vfr_timewarp",clip_id=right[0],enabled=False,native_in_tick="120")
        c=k.call("get_project")["tracks"][0]["clips"]
        c=next(x for x in c if x["id"]==right[0]);assert "native_vfr_timewarp" not in c and abs(c["in_point"]-.12)<1e-15
    return report


def prior_aperture(engine,folder,sources):
    folder.mkdir()
    clips=[]
    with Kimo(str(engine)) as k:
        k.call("new_project",width=CANVAS[0],height=CANVAS[1],fps=float(RATE),render_quality="current")
        k.call("set_color_pipeline",settings=settings(3));k.call("project_set",auto_motion_blur=0)
        t=k.call("add_track")["track_id"]
        old_maps=[]
        for i,source in enumerate(sources[:2]):
            aid=k.call("import_media",path=str(source[0]))["asset_id"]
            c=k.call("add_clip",track_id=t,source_type="media",asset_id=aid,start=sec(START+i*5),duration=sec(5),in_point=.123)["clip_id"]
            k.call("set_original_vfr_conform",asset_id=aid,enabled=True,**opts(source))
            k.call("set_speed",clip_id=c,speed=1000/1001)
            clips.append(c)
            # Exact arithmetic source seconds through the legacy rate.
            old_maps.extend((i,Fraction(123)+Fraction(j*1000,1)/RATE*Fraction(1000,1001)) for j in range(5))
        path=folder/"old-aperture.kimo";k.call("save_project",path=str(path))
        doc=json.loads(path.read_text());assert doc["kimo"]["schema_version"]==31
        assert all("native_vfr_timewarp" not in c for t in doc["tracks"] for c in t["clips"])
        output=folder/"frames";k.call("export_scene_linear_exr_sequence",dest_dir=str(output),start_frame=START,frame_count=10,alpha_mode="associated")
        manifest=json.loads((output/"manifest.json").read_text());rows=[]
        for j,(entry,(idx,q)) in enumerate(zip(manifest["frames"],old_maps,strict=True)):
            assert file_sha(output/entry["file"])==entry["sha256"]
            got=pixels(output/entry["file"],3,"associated",START+j)
            rows.append(check(got,frame_oracle(sources[idx],bisect_right(PTS,q)-1,3),str(j)))
    return binding_wire(path),rows


def panel(out,records):
    folder=out/"split-reopened";m=json.loads((folder/"manifest.json").read_text())
    # Six actual picture samples taken on the speedboat timewarp, with exact
    # native clock positions labelled (not generated illustrations).
    chosen=[0,3,5,7,12,16]
    pane=Image.new("RGB",(768,390),(18,21,25));draw=ImageDraw.Draw(pane)
    draw.text((7,6),"Kimo native VFR timewarp | continuous stock, exact selected source PTS",fill="white")
    for slot,j in enumerate(chosen):
        i=COUNT+j;item=m["frames"][i];record=records[i]
        frame=pixels(folder/item["file"],3,"associated",START+i)
        rgb=(frame[...,:3] @ matrix(ACESCG,REC709).T).clip(0,1)
        rgb=np.where(rgb<=.0031308,rgb*12.92,1.055*rgb**(1/2.4)-.055)
        rgb=rgb+(.14*(1-frame[...,3,None]))
        x=(slot%3)*256;y=26+(slot//3)*176
        pane.paste(Image.fromarray(np.rint(rgb.clip(0,1)*255).astype("u1")).resize((256,160)),(x,y))
        draw.text((x+3,y+161),f"record {j:02} | native {record['native_ordinal']:02} | PTS {PTS[record['native_ordinal']]}ms",fill="white")
    draw.text((7,380),"CC0 speedboat derivative | working-linear aperture + grade | display-only sRGB",fill="white")
    pane.save(out/"native-timewarp-stock.png")


def stock_review(out,records):
    """Slow 8fps display-only review of actual native EXR stock frames."""
    folder=out/"split-reopened";manifest=json.loads((folder/"manifest.json").read_text())
    frames=[]
    for n in range(2*COUNT):
        item=manifest["frames"][n];rec=records[n]
        f=pixels(folder/item["file"],3,"associated",START+n)
        alpha=f[...,3,None].astype(np.float64)
        # Native associated linear RGB over an explicit scene-linear checker
        # before display-only sRGB encoding. Do not regrade/retime the proof.
        yy,xx=np.indices(f.shape[:2]);back=np.where((xx//8+yy//8)%2==0,.035,.09)
        rgb=np.clip(f[...,:3] @ matrix(ACESCG,REC709).T+back[...,None]*(1-alpha),0,1)
        rgb=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)
        im=Image.new("RGB",(640,448),(20,22,27));draw=ImageDraw.Draw(im)
        im.paste(Image.fromarray(np.rint(rgb*255).astype("u1")).resize((640,400)),(0,0))
        name="Mount Hood (BT.709)" if n<COUNT else "Speedboat (scene HLG)"
        draw.text((6,405),f"{name} | Kimo record {rec['full_curve_record']:02} | Native {rec['native_ordinal']:02}, PTS {PTS[rec['native_ordinal']]}ms",fill="white")
        draw.text((6,422),"Actual working-linear EXR frames | slow 8fps technical review | CC0 stock derivative",fill="white")
        frames.append(np.asarray(im).tobytes())
    movie=out/"native-timewarp-stock-review.mp4"
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt","rgb24","-s","640x448",
                    "-r","8","-i","-","-an","-c:v","libx264","-threads:v","1","-pix_fmt","yuv420p",
                    "-crf","18","-movflags","+faststart","-n",str(movie)],input=b"".join(frames),check=True)
    probe=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(movie)]))
    assert len(probe["streams"])==1 and probe["streams"][0]["codec_type"]=="video"
    assert probe["streams"][0]["nb_frames"]==str(2*COUNT) and probe["streams"][0]["avg_frame_rate"]=="8/1"
    return {"frames":2*COUNT,"review_fps":8,"audio":False,"sha256":file_sha(movie)}


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("speedboat","mount","out","engine","legacy-engine"):
        ap.add_argument("--"+key,type=Path,required=key in ("speedboat","mount","out"))
    ap.add_argument("--fixtures-only",action="store_true")
    a=ap.parse_args()
    if not a.fixtures_only and not(a.engine and a.legacy_engine):ap.error("candidate and accepted W33 engine required")
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    speed,mount=a.speedboat.resolve(),a.mount.resolve()
    assert file_sha(speed)==STOCK_SHA and file_sha(mount)==MT_SHA
    sources=create_fixtures(out,speed,mount)[:3]
    result={"openexr_sdk":OpenEXR.__version__,"stock_credit":"bellergy and Pastelitodepapa, CC0 stock; authored derivatives, no HDR acquisition claim",
        "fixtures_only":a.fixtures_only,"record_rate":"24000/1001",
        "sources":[dict(sha256=file_sha(s[0]),profile=s[-1],native_frame_hashes=list(map(digest,s[4]))) for s in sources],
        "maps":[dict(tick_den=den,keys=keys_json(keys),samples=[dict(tick=str(q),ordinal=i) for q,i in ledger(den,keys)]) for den,keys in MAPS]}
    for den,keys in MAPS:
        ords=[i for q,i in ledger(den,keys)]
        assert len(set(ords))<len(ords) and any(a>b for a,b in zip(ords,ords[1:])) and any(a<b for a,b in zip(ords,ords[1:]))
    if a.legacy_engine:
        old=a.legacy_engine.resolve();result["legacy_engine_sha256"]=file_sha(old)
        with Kimo(str(old)) as k:assert "set_original_vfr_timewarp" not in {v["name"] for v in k.tools()}
        old_ap,old_ap_frames=prior_aperture(old,out/"old-aperture-baseline",sources)
        p8=out/"legacy-v1.mp4";r8=make_synthetic(p8,96,64)
        p10=out/"legacy-v2.mp4";r10=make_authored(p10,P422)
        ph=out/"legacy-v3.mp4";rh=encode(ph,P420,96,64,synth(P420,96,64))
        old_inputs=[(p8,"yuv420p",r8,False),(p10,P422,r10,False),(ph,P420,rh,True)]
        old_wire,old_rows=cut_project(old,out/"old-native-baseline",old_inputs)
    if not a.fixtures_only:
        new=a.engine.resolve();result["engine_sha256"]=file_sha(new);assert result["engine_sha256"]!=result["legacy_engine_sha256"]
        result["native"]=run(new,out,sources)
        with Kimo(str(old)) as k:
            result["old_reader_refusal"]=checked_refusal(k,"load_project","schema_version 32 is newer",path=str(out/"warped-split.kimo"))
        new_ap,new_ap_frames=prior_aperture(new,out/"old-aperture-candidate",sources)
        new_wire,new_rows=cut_project(new,out/"old-native-candidate",old_inputs)
        assert old_ap==new_ap and old_wire==new_wire
        assert [r["rgba_sha256"] for r in old_ap_frames]==[r["rgba_sha256"] for r in new_ap_frames]
        assert [r["rgba_sha256"] for r in old_rows]==[r["rgba_sha256"] for r in new_rows]
        result["legacy_exact"]={"aperture_binding_wire_bytes":len(old_ap),"native_binding_wire_bytes":len(old_wire),
            "aperture_rgba_bytes":sum(r["rgba_bytes"] for r in new_ap_frames),"native_rgba_bytes":sum(r["rgba_bytes"] for r in new_rows),
            "aperture_wire_sha256":digest(new_ap),"native_wire_sha256":digest(new_wire),
            "frames":[r["rgba_sha256"] for r in new_ap_frames+new_rows]}
        panel(out,result["native"]["split_reopened"])
        result["display_review"]=stock_review(out,result["native"]["split_reopened"])
    path=out/"proof.json";path.write_text(json.dumps(result,indent=2)+"\n")
    print("native timewarp proof SHA256",file_sha(path),flush=True)

if __name__=="__main__":main()

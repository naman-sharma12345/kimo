"""Independent SDK proof of full native physical scene plates and exact detached return.

Two actual silent CC0 stock derivatives retain their reviewed irregular PTS,
8/10-bit words, source-native raster and scene-linear gamut. A non-key split
of explicit timewarp is turned over with physical handles. Official OpenEXR
SDK authors distinct opaque facility results; Kimo's detached record package
must preserve their bytes and replay exact original sampled ordinal windows.
"""
import argparse
from bisect import bisect_right
from copy import deepcopy
from fractions import Fraction
import json
import os
from pathlib import Path

import numpy as np
import OpenEXR
from PIL import Image,ImageDraw

from managed_native_aperture import (
    CANVAS,GRADE,MT_SHA,STOCK_SHA,create_fixtures,frame_oracle,spatial,creative,check,
)
from managed_native_scene_hlg import HLG,PTS,REC2020,scene_oracle,digest
from managed_native_timewarp import MAPS,COUNT,keys_json,ledger,set_map
from managed_native_vfr_stock import ACESCG,REC709,RATE,START,expected,rec709_native,matrix,sec,settings
from managed_vfr_creative_stock import checked_refusal,pixels,prop
from verified_vfr_stock import Kimo,file_sha

SPLIT=7
HANDLES=[2,3]
ALT=(4,[(0,3600),(4,2400),(6,2400),(10,1301),(12,1301),(16,2800),(20,1400)])
PLATE_SCHEMA="kimo.native-vfr-scene-plate.1"
FACILITY_SCHEMA="kimo.native-vfr-facility-return.1"


def native_frame(src,ordinal,gamut):
    p,pf,w,h,raw,is_hlg,geom=src
    return scene_oracle(raw[ordinal],pf,w,h,gamut) if is_hlg else expected(rec709_native(raw[ordinal],w,h),gamut)


def file_name(n):
    return f"frame-{n:06}.exr"


def sdk_plate(path,frame_num,raster,gamut):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        h,ch=f.header(),f.channels()
        assert set(ch)==set("RGBA") and all(v.pixels.dtype==np.float32 for v in ch.values())
        np.testing.assert_allclose(h["chromaticities"],(REC709 if gamut==0 else ACESCG).ravel(),rtol=0,atol=1e-6)
        assert h["whiteLuminance"]==100. and h["pixelAspectRatio"]==1.
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==frame_num
        assert (h["kimoPlateRateNum"],h["kimoPlateRateDen"])==(RATE.numerator,RATE.denominator)
        arr=np.stack([ch[k].pixels.copy() for k in "RGBA"],axis=2)
    assert arr.shape==(raster[1],raster[0],4) and np.isfinite(arr).all()
    return arr


def facility_image(frame,ordinal):
    # Independent SDK facility result. Keep the actual stock photo and
    # deliberately introduce a small signed/above-unity patch with ordinal-
    # dependent energy, making every returned frame independently distinct.
    out=frame.copy()
    h,w,_=out.shape
    ys=slice(h//2-3,h//2+4);xs=slice(w//2-5,w//2+6)
    out[ys,xs,:3]=np.array([-.125,.75+ordinal/16,2.5+ordinal/32],np.float32)
    return out


def author_exr(path,frame,number,gamut,alpha=None,white=100.,half=False):
    header=dict(compression=OpenEXR.ZIP_COMPRESSION,type=OpenEXR.scanlineimage,
        chromaticities=tuple(float(x) for x in (REC709 if gamut==0 else ACESCG).ravel()),
        whiteLuminance=float(white),pixelAspectRatio=1.,kimoAlphaMode="straight",
        kimoPlateFrame=int(number),kimoPlateRateNum=int(RATE.numerator),kimoPlateRateDen=int(RATE.denominator))
    channels={k:np.ascontiguousarray(frame[...,i],dtype=np.float16 if half else np.float32) for i,k in enumerate("RGBA")}
    if alpha is not None:channels["A"][0,0]=alpha
    with OpenEXR.File(header,channels) as f:f.write(str(path))


def prior_render(k,folder,gamut,first,count):
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(folder),start_frame=first,frame_count=count,alpha_mode="associated")
    m=folder/"manifest.json"
    assert r["manifest_sha256"]==file_sha(m)
    return [digest(pixels(folder/item["file"],gamut,"associated",first+i).tobytes())
            for i,item in enumerate(json.loads(m.read_text())["frames"])]


def setup(k,src,gamut,den,keys,folder):
    k.call("new_project",width=CANVAS[0],height=CANVAS[1],fps=float(RATE),render_quality="current")
    k.call("project_set",auto_motion_blur=0);k.call("set_color_pipeline",settings=settings(gamut))
    tr=k.call("add_track")["track_id"];aid=k.call("import_media",path=str(src[0]))["asset_id"]
    clip=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START),duration=sec(COUNT),in_point=.123)["clip_id"]
    k.call("set_original_vfr_conform",asset_id=aid,enabled=True,reformat=src[-1],**({"source_color":HLG} if src[-2] else {}))
    set_map(k,clip,den,keys)
    for name,v in [("x",3),("y",-2),("opacity",.75)]:prop(k,clip,name,v)
    k.call("add_managed_linear_effect",clip_id=clip,kind="linear_grade",params=GRADE)
    right=k.call("split_clip",clip_id=clip,at=sec(START+SPLIT))["right_clip_id"]
    # Existing W34 native record path must remain bit-for-bit unchanged.
    record=prior_render(k,folder,gamut,START+SPLIT,COUNT-SPLIT)
    return aid,right,record


def verify_plate(folder,src,gamut,aid,clip,den,keys):
    m=json.loads((folder/"plate-map.json").read_text());l=m["ledger"]
    assert m["schema"]==PLATE_SCHEMA and (m["transfer"],m["alpha"],m["sample_type"])==("scene_linear","straight","FLOAT32")
    _,_,w,h,raw,is_hlg,geom=src
    q=ledger(den,keys)[SPLIT:];ords=[v[1] for v in q];lo=min(ords);hi=max(ords)+1
    assert l["asset_id"]==aid and l["clip_id"]==clip and l["original_sha256"]==file_sha(src[0])
    assert l["source_raster"]==[w,h] and l["record_canvas"]==CANVAS and l["reformat"]==geom
    assert l["record_interval"]==[START+SPLIT,START+COUNT] and l["record_rate"]==[RATE.numerator,RATE.denominator]
    assert l["source_time_base"]==[1,1000] and l["source_out_exclusive_pts"]==1200
    assert l["shot_native_envelope"]==[lo,hi] and l["handles"]==HANDLES
    assert l["review_recipe"]["x"]==3 and l["review_recipe"]["y"]==-2 and l["review_recipe"]["opacity"]==.75
    assert len(l["physical_frames"])==hi-lo+sum(HANDLES)
    assert len(m["frames"])==len(l["physical_frames"])
    records=[]
    for j,(physical,file) in enumerate(zip(l["physical_frames"],m["frames"],strict=True)):
        ordinal=lo-HANDLES[0]+j;num=1001-HANDLES[0]+j
        assert physical==dict(plate_index=j,plate_frame=num,source_ordinal=ordinal,source_pts=PTS[ordinal],
            source_interval_end_pts=PTS[ordinal+1] if ordinal+1<len(PTS) else 1200,native_words_sha256=digest(raw[ordinal]))
        assert file["plate_frame"]==num and file["source_ordinal"]==ordinal and file["file"]==file_name(num)
        path=folder/file["file"];assert path.stat().st_size==file["bytes"] and file_sha(path)==file["sha256"]
        actual=sdk_plate(path,num,[w,h],gamut);assert np.all(actual[...,3]==1.)
        expected_raw=native_frame(src,ordinal,gamut)
        assert digest(actual.tobytes())==file["decoded_rgba_f32le_sha256"]
        records.append(dict(plate_frame=num,source_ordinal=ordinal,**check(actual,expected_raw,str(path))))
    for i,(r,(tick,ordinal)) in enumerate(zip(l["record_frame_map"],q,strict=True)):
        j=ordinal-(lo-HANDLES[0]);f=l["physical_frames"][j]
        assert r==dict(record_frame=START+SPLIT+i,source_tick_num=str(tick.numerator),source_tick_den=str(tick.denominator),
            plate_index=j,plate_frame=f["plate_frame"],source_ordinal=ordinal)
    assert len(set(ords))<len(ords) and any(a>b for a,b in zip(ords,ords[1:])) and any(a<b for a,b in zip(ords,ords[1:]))
    return m,records


def make_facility(folder,plate,plate_dir):
    folder.mkdir();l=plate["ledger"]
    result={"schema":FACILITY_SCHEMA,"plate_manifest_sha256":file_sha(plate_dir/"plate-map.json"),
        "source_original_sha256":l["original_sha256"],"source_asset_id":l["asset_id"],"source_clip_id":l["clip_id"],
        "facility_shot_id":"independent stock shot","facility_version":"v001","source_raster":l["source_raster"],
        "working_gamut":l["working_gamut"],"reference_white":100.,"transfer":"scene_linear","alpha":"straight",
        "sample_type":"FLOAT32","frames":[]}
    authored=[]
    for info in plate["frames"]:
        n,ord_=info["plate_frame"],info["source_ordinal"]
        raw=sdk_plate(plate_dir/info["file"],n,l["source_raster"],l["working_gamut"])
        frame=facility_image(raw,ord_);path=folder/info["file"]
        author_exr(path,frame,n,l["working_gamut"])
        assert np.array_equal(sdk_plate(path,n,l["source_raster"],l["working_gamut"]).view("u4"),frame.view("u4"))
        result["frames"].append(dict(plate_frame=n,source_ordinal=ord_,file=info["file"],bytes=path.stat().st_size,sha256=file_sha(path)))
        authored.append(frame)
    (folder/"return-manifest.json").write_text(json.dumps(result,indent=2)+"\n")
    return result,authored


def verify_return(engine,folder,plate,facility,authored,plate_dir,facility_dir,mode):
    l=plate["ledger"];g=l["working_gamut"]
    m=json.loads((folder/"return-map.json").read_text())
    assert m["review_mode"]==mode and m["record_frame_map"]==l["record_frame_map"]
    assert m["record_project_sha256"]==file_sha(folder/"record.kimo")
    assert file_sha(folder/"original"/"plate-map.json")==file_sha(plate_dir/"plate-map.json")
    assert file_sha(folder/"facility"/"return-manifest.json")==file_sha(facility_dir/"return-manifest.json")
    doc=json.loads((folder/"record.kimo").read_text())
    assert [doc["width"],doc["height"]]==CANVAS and doc["fps"]==float(RATE)
    assert len(doc["editorial"]["pinned_media"])==len(authored)
    returned=m["returned_frames"];prepared=[]
    for i,(row,orig,ret,f) in enumerate(zip(returned,plate["frames"],facility["frames"],authored,strict=True)):
        assert file_sha(folder/"original"/orig["file"])==file_sha(plate_dir/orig["file"])==orig["sha256"]
        assert file_sha(folder/"facility"/ret["file"])==file_sha(facility_dir/ret["file"])==ret["sha256"]
        assert row["facility_native_rgba_f32le_sha256"]==digest(f.tobytes())
        path=folder/row["record_file"];b=path.read_bytes()
        assert file_sha(path)==row["record_file_sha256"] and b[:8]==b"KIMOPX01"
        assert int.from_bytes(b[8:12],"little")==CANVAS[0] and int.from_bytes(b[12:16],"little")==CANVAS[1]
        assert digest(b[16:])==row["record_straight_rgba_f32le_sha256"]
        cached=np.frombuffer(b[16:],"<f4").reshape(CANVAS[1],CANVAS[0],4)
        prepared.append(cached.copy())
    # Verify exact still-run placement, including repeated reverse/hold
    # native frames, without any native timewarp or generic rate replay.
    actual=[]
    for run in m["placed_runs"]:
        clip=next(c for c in doc["tracks"][0]["clips"] if c["id"]==run["clip_id"])
        assert clip["speed"]==1. and clip["in_point"]==0. and "native_vfr_timewarp" not in clip
        actual.extend([run["plate_index"]]*(run["record_out_exclusive_frame"]-run["record_start_frame"]))
    assert actual==[r["plate_index"] for r in l["record_frame_map"]]
    with Kimo(str(engine)) as k:
        k.call("load_project",path=str(folder/"record.kimo"))
        start,end=l["record_interval"];out=folder/"record-proof"
        r=k.call("export_scene_linear_exr_sequence",dest_dir=str(out),start_frame=start,frame_count=end-start,alpha_mode="associated")
        m2=out/"manifest.json";assert r["manifest_sha256"]==file_sha(m2)
        results=[]
        seen={}
        for i,(entry,row) in enumerate(zip(json.loads(m2.read_text())["frames"],l["record_frame_map"],strict=True)):
            p=out/entry["file"];assert file_sha(p)==entry["sha256"]
            got=pixels(p,g,"associated",start+i)
            idx=row["plate_index"]
            want=spatial(authored[idx],l["reformat"])
            if mode=="review_recipe":want=creative(want,3,-2,.75,"associated")
            result=dict(record_frame=start+i,source_ordinal=row["source_ordinal"],**check(got,want,p.name))
            if idx in seen:assert result["rgba_sha256"]==seen[idx]
            seen[idx]=result["rgba_sha256"];results.append(result)
    # Compare prepared stills independently too: the review recipe writes
    # straight RGB then alpha, before the detached timeline associates it.
    for i,(got,f) in enumerate(zip(prepared,authored,strict=True)):
        want=spatial(f,l["reformat"])
        if mode=="review_recipe":
            # Existing independent helper's straight round-trip can differ by
            # one float32 ULP from straight KIMOPX preparation.
            want=creative(want,3,-2,.75,"straight")
        check(got,want,f"prepared {i}")
    return results


def mutate_manifest(dir,manifest,edit,fn):
    m=dir/"return-manifest.json";old=m.read_bytes()
    bad=deepcopy(manifest);edit(bad);m.write_text(json.dumps(bad))
    try:return fn(file_sha(m))
    finally:m.write_bytes(old)


def proof_source(engine,base,out,src,gamut,map_):
    out.mkdir()
    den,keys=map_;report={}
    with Kimo(str(base)) as k:
        _,_,previous=setup(k,src,gamut,den,keys,out/"legacy-native-review")
    with Kimo(str(engine)) as k:
        aid,clip,native=setup(k,src,gamut,den,keys,out/"candidate-native-review")
        assert previous==native
        report["unchanged_native_record_hashes"]=native
        before=k.call("get_project");original_sha=file_sha(src[0])
        plate_dir=out/"plate"
        args=dict(clip_id=clip,handle_frames_before=HANDLES[0],handle_frames_after=HANDLES[1])
        result=k.call("export_native_vfr_scene_plate",output_dir=str(plate_dir),**args)
        assert result["project_changed"] is False and k.call("get_project")==before
        assert result["manifest_sha256"]==file_sha(plate_dir/"plate-map.json")
        plate,report["physical_plate"]=verify_plate(plate_dir,src,gamut,aid,clip,den,keys)
        report["plate_manifest_sha256"]=result["manifest_sha256"]
        refused=report["refusals"]={}
        bad=out/"missing-handles"
        refused["missing_handles"]=checked_refusal(k,"export_native_vfr_scene_plate","physical source handles",clip_id=clip,
            output_dir=str(bad),handle_frames_before=1000);assert not bad.exists()
        refused["existing_plate"]=checked_refusal(k,"export_native_vfr_scene_plate","never overwrite",output_dir=str(plate_dir),**args)
        assert file_sha(plate_dir/"plate-map.json")==result["manifest_sha256"]
        # Actual original source same-stat change must not publish a plate.
        p=src[0];data=p.read_bytes();st=p.stat();changed=bytearray(data);changed[-1]^=1
        try:
            p.write_bytes(changed);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
            bad=out/"stale-source"
            refused["stale_source"]=checked_refusal(k,"export_native_vfr_scene_plate","changed",output_dir=str(bad),**args)
            assert not bad.exists()
        finally:p.write_bytes(data);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
        facdir=out/"facility";facility,authored=make_facility(facdir,plate,plate_dir)
        facsha=file_sha(facdir/"return-manifest.json")
        report["facility_manifest_sha256"]=facsha
        return_args=dict(plate_directory=str(plate_dir),plate_manifest_sha256=result["manifest_sha256"],
            return_directory=str(facdir),return_manifest_sha256=facsha)
        for mode in ("aperture_only","review_recipe"):
            dest=out/mode
            r=k.call("ingest_native_vfr_scene_return",output_dir=str(dest),review_mode=mode,**return_args)
            assert r["project_changed"] is False and k.call("get_project")==before
            assert r["manifest_sha256"]==file_sha(dest/"return-map.json")
            report[mode]=verify_return(engine,dest,plate,facility,authored,plate_dir,facdir,mode)
        prior=file_sha(out/"review_recipe"/"return-map.json")
        refused["prior_return_untouched"]=checked_refusal(k,"ingest_native_vfr_scene_return","never overwrite",
            output_dir=str(out/"review_recipe"),review_mode="review_recipe",**return_args)
        assert file_sha(out/"review_recipe"/"return-map.json")==prior
        # Negative manifest cases are explicitly rehashed so semantic
        # checks must reject, not merely a stale receipt.
        def bad_fac(name,edit,reason):
            dest=out/name
            def invoke(sha):
                args=dict(return_args,return_manifest_sha256=sha,output_dir=str(dest),review_mode="aperture_only")
                return checked_refusal(k,"ingest_native_vfr_scene_return",reason,**args)
            refused[name]=mutate_manifest(facdir,facility,edit,invoke);assert not dest.exists()
        bad_fac("wrong_gamut",lambda m:m.update(working_gamut=3-gamut),"matching original raster")
        bad_fac("missing_handle",lambda m:m["frames"].pop(0),"every native physical")
        bad_fac("ordinal_order",lambda m:m["frames"].reverse(),"identity/order")
        bad_fac("wrong_provenance",lambda m:m.update(source_original_sha256="0"*64),"provenance")
        # Forge a physically impossible record source coordinate but rehash
        # both manifests. Exact half-open mapping must still reject.
        mp=plate_dir/"plate-map.json";old=mp.read_bytes()
        fp=facdir/"return-manifest.json";fold=fp.read_bytes()
        try:
            forged=deepcopy(plate);r=forged["ledger"]["record_frame_map"][0]
            row=forged["ledger"]["physical_frames"][r["plate_index"]]
            r["source_tick_num"]=str(row["source_interval_end_pts"]);r["source_tick_den"]="1"
            mp.write_text(json.dumps(forged));f2=deepcopy(facility);f2["plate_manifest_sha256"]=file_sha(mp)
            fp.write_text(json.dumps(f2));dest=out/"forged-half-open"
            refused["forged_half_open"]=checked_refusal(k,"ingest_native_vfr_scene_return","half-open interval",
                **dict(return_args,plate_manifest_sha256=file_sha(mp),return_manifest_sha256=file_sha(fp),output_dir=str(dest),review_mode="review_recipe"))
            assert not dest.exists()
        finally:mp.write_bytes(old);fp.write_bytes(fold)
        # Actual re-authored SDK frame negatives, each with new reviewed SHA.
        row=facility["frames"][0];file=facdir/row["file"];old=file.read_bytes()
        for name,kwargs,reason in [("nonopaque",{"alpha":.5},"opaque"),("white_header",{"white":101.},"white"),("half_storage",{"half":True},"FLOAT")]:
            try:
                file.unlink();author_exr(file,authored[0],row["plate_frame"],gamut,**kwargs)
                bad_fac(name,lambda m:m["frames"][0].update(sha256=file_sha(file),bytes=file.stat().st_size),reason)
            finally:file.write_bytes(old)
        # Real same-stat facility replacement with unchanged reviewed manifest.
        st=file.stat();changed=bytearray(old);changed[-1]^=1
        try:
            file.write_bytes(changed);os.utime(file,ns=(st.st_atime_ns,st.st_mtime_ns));dest=out/"stale-facility"
            refused["same_stat_facility"]=checked_refusal(k,"ingest_native_vfr_scene_return","content identity mismatch",
                output_dir=str(dest),review_mode="review_recipe",**return_args);assert not dest.exists()
        finally:file.write_bytes(old);os.utime(file,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert file_sha(facdir/"return-manifest.json")==facsha and file_sha(plate_dir/"plate-map.json")==result["manifest_sha256"]
        assert k.call("get_project")==before and file_sha(src[0])==original_sha
    return report


def panel(out,reports,sources):
    canvas=Image.new("RGB",(768,420),(18,21,26));draw=ImageDraw.Draw(canvas)
    for i,(folder,gamut) in enumerate([(out/"mount",0),(out/"speedboat",3)]):
        plate=json.loads((folder/"plate"/"plate-map.json").read_text());l=plate["ledger"];r=l["record_frame_map"][2]
        file=l["physical_frames"][r["plate_index"]];name=file_name(file["plate_frame"])
        native=sdk_plate(folder/"plate"/name,file["plate_frame"],l["source_raster"],gamut)
        rr=folder/"review_recipe"/"record-proof";m=json.loads((rr/"manifest.json").read_text())
        ret=pixels(rr/m["frames"][2]["file"],gamut,"associated",l["record_interval"][0]+2)
        for j,frame in enumerate((native,ret)):
            a=frame[...,3,None]
            rgb=frame[...,:3] if gamut==0 else frame[...,:3]@matrix(ACESCG,REC709).T
            rgb=(rgb+.12*(1-a)).clip(0,1)
            rgb=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)
            x=j*384;y=i*198
            canvas.paste(Image.fromarray(np.rint(rgb*255).astype("u1")).resize((384,172)),(x,y))
            draw.text((x+5,y+177),f"{'Native full-raster plate' if not j else 'Facility returned record'} | native {r['source_ordinal']} / plate {r['plate_frame']}",fill="white")
    draw.text((7,400),"CC0 stock derivatives | actual verified native/returned FLOAT32 EXRs | display-only sRGB",fill="white")
    canvas.save(out/"native-vfr-scene-turnover.png")


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for k in ("speedboat","mount","engine","legacy-engine","out"):
        ap.add_argument("--"+k,type=Path,required=k in ("speedboat","mount","out"))
    ap.add_argument("--fixtures-only",action="store_true")
    a=ap.parse_args()
    if not a.fixtures_only and not(a.engine and a.legacy_engine):ap.error("candidate and accepted W34 engine required")
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    speed,mount=a.speedboat.resolve(),a.mount.resolve()
    assert file_sha(speed)==STOCK_SHA and file_sha(mount)==MT_SHA
    sources=create_fixtures(out,speed,mount)[:2]
    result={"openexr_sdk":OpenEXR.__version__,"fixtures_only":a.fixtures_only,
        "source_credit":"Mount Hood (Pastelitodepapa) and speedboat (bellergy), CC0; explicitly authored native clock/color derivatives, not HDR camera acquisition.",
        "native_sha256":[file_sha(s[0]) for s in sources],"source_dims":[[s[2],s[3]] for s in sources]}
    if a.legacy_engine:
        old=a.legacy_engine.resolve();result["legacy_engine_sha256"]=file_sha(old)
        with Kimo(str(old)) as k:
            names={v["name"] for v in k.tools()}
            assert "export_native_vfr_scene_plate" not in names and "ingest_native_vfr_scene_return" not in names
    if not a.fixtures_only:
        engine=a.engine.resolve();result["engine_sha256"]=file_sha(engine)
        assert result["engine_sha256"]!=result["legacy_engine_sha256"]
        result["mount"]=proof_source(engine,old,out/"mount",sources[0],0,MAPS[0])
        result["speedboat"]=proof_source(engine,old,out/"speedboat",sources[1],3,ALT)
        panel(out,result,sources)
    f=out/"proof.json";f.write_text(json.dumps(result,indent=2)+"\n")
    print("native VFR scene plate proof SHA256",file_sha(f),flush=True)

if __name__=="__main__":main()

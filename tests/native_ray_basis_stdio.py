#!/usr/bin/env python3
"""Bounded serial full-quality native A/B on a retained reviewed scene plan.

Only run in the native build/render queue. Requires the CC0 source and reviewed
texture fixture already available; this does not download or alter them.
Re-turn over ONE original ordinal losslessly, keep the same camera, scene,
pixel grid and angular-sun samples, and compare native float32 output against
both the old binary and its retained original full-shot staged EXR.
"""
import argparse
import copy
import hashlib
import json
import os
import shutil
import struct
import sys
import time
from fractions import Fraction
from pathlib import Path
from unittest.mock import patch

def sha(path):
    h=hashlib.sha256()
    with open(path,"rb") as f:
        for b in iter(lambda:f.read(1<<20),b""):h.update(b)
    return h.hexdigest()

def read(path):
    return json.loads(path.read_text())

def dump(path,v):
    path.write_text(json.dumps(v,indent=2))

def exr_parts(path):
    # Exact encoded proof, without a second PIZ decoder. The native producer
    # already bit-verifies its own float EXR write/readback. Parse single-part
    # tiled header attributes by name, then compare the entire lossless chunk
    # offset table and encoded pixel stream. Hash-map attribute ordering can
    # vary while the declared attributes remain identical.
    data=path.read_bytes()
    assert struct.unpack_from("<I",data)[0]==20000630
    version=struct.unpack_from("<I",data,4)[0]
    assert version&0xff==2 and version&0x200 and not(version&0x1000),version
    pos=8;attrs={}
    def cstring():
        nonlocal pos
        end=data.index(b"\0",pos);value=data[pos:end];pos=end+1
        return value
    while True:
        name=cstring()
        if not name:break
        assert name not in attrs
        kind=cstring();size=struct.unpack_from("<I",data,pos)[0];pos+=4
        assert size<=len(data)-pos
        attrs[name]=(kind,data[pos:pos+size]);pos+=size
    assert b"channels" in attrs and b"tiles" in attrs
    kind,stamp=attrs[b"kimoPlateFrame"];assert kind==b"int" and len(stamp)==4
    return version,pos,attrs,struct.unpack("<i",stamp)[0],data[pos:]

def exact_encoded_reference(path,reference,expected_plate_frame):
    current=exr_parts(path)
    assert current[:2]==reference[:2]
    diffs={k for k in set(current[2])|set(reference[2]) if current[2].get(k)!=reference[2].get(k)}
    assert diffs<={b"kimoPlateFrame"},diffs
    assert current[3]==expected_plate_frame
    assert current[4]==reference[4],"lossless EXR chunk streams differ"
    return {"file_sha256":sha(path),"header_bytes":current[1],
        "plate_frame_stamp":current[3],"attr_differences":[k.decode("ascii") for k in sorted(diffs)],
        "encoded_pixel_chunk_stream_sha256":hashlib.sha256(current[4]).hexdigest(),
        "encoded_pixel_chunk_stream_bytes":len(current[4]),"exact_to_original_stage":True}

def strict_pixels(directory,w,h):
    # Strict public Kimo ingest writes the validated, unquantized working
    # float payload (associated alpha is unassociated; here A=1 everywhere).
    m=read(directory/"return-map.json")
    assert len(m["returned_frames"])==len(m["record_frame_map"])==1
    assert m["record_frame_map"][0]["source_ordinal"]==0
    files=list(directory.rglob("*.kimopx"));assert len(files)==1,files
    raw=files[0].read_bytes()
    assert raw[:8]==b"KIMOPX01" and struct.unpack_from("<II",raw,8)==(w,h)
    assert len(raw)==16+w*h*16
    assert all(rgba[3]==1. for rgba in struct.iter_unpack("<4f",raw[16:]))
    return raw,{"return_map_sha256":sha(directory/"return-map.json"),
        "kimopx_sha256":hashlib.sha256(raw).hexdigest(),
        "working_f32_rgba_sha256":hashlib.sha256(raw[16:]).hexdigest(),
        "working_f32_rgba_bytes":len(raw)-16,"working_color":m["working_color"]}

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("old",type=Path);p.add_argument("new",type=Path)
    p.add_argument("--old-sha",required=True);p.add_argument("--new-sha",required=True)
    p.add_argument("--repo",type=Path,required=True)
    p.add_argument("--source",type=Path,required=True)
    p.add_argument("--original-plate",type=Path,required=True)
    p.add_argument("--original-plan",type=Path,required=True)
    p.add_argument("--original-stage-exr",type=Path,required=True)
    p.add_argument("--expected-original-stage-sha",required=True)
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--mem-mb",type=int,default=2048)
    p.add_argument("--timeout",type=int,default=140)
    a=p.parse_args()
    sys.path.insert(0,str(a.repo.resolve()/"examples"))
    from mcp_client import Kimo
    old,new=a.old.resolve(),a.new.resolve()
    assert sha(old)==a.old_sha and sha(new)==a.new_sha
    source=a.source.resolve();original=a.original_plate.resolve()
    authored=a.original_plan.resolve();stage=a.original_stage_exr.resolve()
    pm=read(original/"plate-map.json");q=read(authored/"scene-plan.json")
    assert sha(source)==pm["original_sha256"]
    assert sha(original/"plate-map.json")==q["plate_manifest_sha256"]
    assert sha(original/"plate.mov")==q["plate_movie_sha256"]==pm["output_sha256"]
    assert sha(stage)==a.expected_original_stage_sha
    assert q["schema"]=="kimo.native-shot-composite-plan.2"
    assert q["options"]["pixel_grid"]==2
    assert q["options"]["suns"][0]["samples"]==8 and q["options"]["suns"][0]["angular_radius_deg"]==2.2
    first=q["frames"][0];native=pm["plate_frames"][0]
    assert first["source_ordinal"]==native["source_ordinal"]==0
    assert first["decoded_sha256"]==native["decoded_sha256"]
    w,h=512,288
    rate=Fraction(pm["plate_rate"]["num"],pm["plate_rate"]["den"])
    out=a.out.resolve();out.mkdir(parents=True)
    env={"KIMO_THREADS":"1","KIMO_MEM_MB":str(a.mem_mb),"KIMO_INLINE_IMAGES":"0",
        "KIMO_OBSERVE":"off","KIMO_SPECTATOR":"off","KIMO_AUTO_PROXY":"off"}
    receipt={"old_sha256":a.old_sha,"new_sha256":a.new_sha,"source_sha256":sha(source),
        "original_plan_sha256":sha(authored/"scene-plan.json"),"original_stage_sha256":sha(stage),
        "width":w,"height":h,"grid":2,"sun_samples":8,"sun_radius_deg":2.2,
        "reference_source_ordinal":0,"reference_native_decoded_sha256":first["decoded_sha256"],
        "mem_mb":a.mem_mb,"threads":1}
    ref=out/"source-plate"
    with patch.dict(os.environ,env),Kimo(str(old),timeout=a.timeout) as k:
        c=k.call
        c("new_project",width=w,height=h,fps=float(rate))
        asset=c("import_media",path=str(source))["asset_id"]
        c("pin_original_media",asset_ids=[asset])
        track=c("add_track")["track_id"]
        clip=c("add_clip",track_id=track,source_type="media",asset_id=asset,
               start=0.,in_point=0.,duration=float(1/rate))["clip_id"]
        turnover=c("export_native_shot_plate",clip_id=clip,output_dir=str(ref),
            handle_frames_before=0,handle_frames_after=0,raw_source_only=True,max_output_mib=64)
    selected=read(ref/"plate-map.json")
    assert len(selected["plate_frames"])==1 and len(selected["record_frame_map"])==1
    row=selected["plate_frames"][0]
    assert row["source_ordinal"]==first["source_ordinal"] and row["decoded_sha256"]==first["decoded_sha256"]
    plate_sha=sha(ref/"plate-map.json")
    assert plate_sha==turnover["manifest_sha256"]
    assert selected["plate_rate"]==pm["plate_rate"]
    receipt["single_ordinal_plate_manifest_sha256"]=plate_sha
    plan_dir=out/"one-ordinal-plan";plan_dir.mkdir()
    one=copy.deepcopy(q)
    one["plate_manifest_sha256"]=plate_sha
    one["plate_movie_sha256"]=selected["output_sha256"]
    one["frames"]=[dict(first,plate_frame=row["plate_frame"])]
    # Only the verified plate manifest, its movie and plate frame number
    # change. All original authored scene/options/camera/material bytes stay.
    assert one["scene"]==q["scene"] and one["options"]==q["options"]
    assert one["frames"][0]["camera"]==first["camera"]
    assert one.get("texture_bundle")==q.get("texture_bundle")
    for t in one["texture_bundle"]:
        src=authored/t["file"];dst=plan_dir/t["file"]
        assert src.stat().st_size==t["bytes"] and sha(src)==t["sha256"]
        shutil.copyfile(src,dst);assert sha(dst)==t["sha256"]
    dump(plan_dir/"scene-plan.json",one)
    plan_sha=sha(plan_dir/"scene-plan.json")
    receipt["one_ordinal_plan_sha256"]=plan_sha
    original_stage=exr_parts(stage)
    assert original_stage[3]==first["plate_frame"]
    receipt["original_stage_encoded_pixels"]=exact_encoded_reference(stage,original_stage,first["plate_frame"])
    receipt["verification"]="No external PIZ decoder: exact lossless chunk stream against stage and complete native strict KIMOPX comparison."
    dump(out/"receipt.json",receipt)
    working=[]
    for role,binary in [("old",old),("new",new)]:
        dest=out/(role+"-return")
        with patch.dict(os.environ,env),Kimo(str(binary),timeout=a.timeout) as k:
            c=k.call;info=c("kimo_info")
            then=time.monotonic()
            result=c("render_native_shot_composite_return",plate_directory=str(ref),
                plate_manifest_sha256=plate_sha,plan_directory=str(plan_dir),
                plan_manifest_sha256=plan_sha,output_dir=str(dest),max_output_mib=96)
            elapsed=time.monotonic()-then
        mf=read(dest/"return-manifest.json")
        assert sha(dest/"return-manifest.json")==result["return_manifest_sha256"]
        assert len(mf["frames"])==1
        frame=dest/f"frame-{row['plate_frame']:06}.exr"
        assert sha(frame)==mf["frames"][0]["sha256"]
        encoded=exact_encoded_reference(frame,original_stage,row["plate_frame"])
        stats=read(dest/"native-composite-receipt.json")["frames"][0]["stats"]
        assert stats["beauty"]["primary_rays"]==w*h*4
        assert stats["beauty"]["textured_subsamples"]>0
        assert stats["beauty"]["shadow_rays"]+stats["receiver"]["shadow_rays"]>0
        receipt[role]={"server":info,"seconds_native_command":elapsed,
            "encoded_original_stage_proof":encoded,"stats":stats}
        dump(out/"receipt.json",receipt)
        # Reopen only the completed verified return; never rerender it. Keep
        # this strict ingestion timing separate from the native command.
        record=out/(role+"-strict-ingest")
        with patch.dict(os.environ,env),Kimo(str(binary),timeout=a.timeout) as k:
            then=time.monotonic()
            k.call("ingest_native_shot_return",plate_directory=str(ref),
                plate_manifest_sha256=plate_sha,return_directory=str(dest),
                return_manifest_sha256=result["return_manifest_sha256"],output_dir=str(record),
                max_output_mib=128)
            elapsed_ingest=time.monotonic()-then
        raw,pixel= strict_pixels(record,w,h)
        receipt[role]["strict_native_ingest"]=dict(pixel,seconds_ingest_only=elapsed_ingest)
        working.append(raw)
        dump(out/"receipt.json",receipt)
    assert working[0]==working[1],"strict native f32 working pixels changed"
    assert receipt["old"]["stats"]==receipt["new"]["stats"],"native visibility/work/sample counters changed"
    receipt["exact_strict_native_kimopx_bytes"]=True
    receipt["exact_pixel_count"]=w*h
    receipt["exact_f32_sample_count"]=w*h*4
    receipt["same_frame_exact"]=True
    receipt["same_sample_visibility_traversal_counters"]=True
    receipt["wall_time_note"]="One observation per identical full-quality one-ordinal native command, including preparation/decode/readback. If candidate combines ray and texture optimizations, timing is combined; not isolated shear speed."
    dump(out/"receipt.json",receipt);print(json.dumps(receipt,indent=2))

if __name__=="__main__":main()

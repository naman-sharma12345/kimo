"""Independent packed RGB10 DPX density interchange proof.

Native DPX fixtures are authored by FFmpeg's real DPX encoder in both byte
orders; independent FFmpeg decoding proves exact original RGB code words.
The explicit density declaration is authored, not inferred scanner calibration.
OpenEXR SDK compares actual complete Kimo working-linear output rasters.
"""
import argparse
from copy import deepcopy
import json
import math
import os
from pathlib import Path
import struct
import subprocess

import numpy as np
import OpenEXR
from PIL import Image,ImageDraw

from managed_native_aperture import MT_SHA,STOCK_SHA,check
from managed_native_scene_hlg import (REC2020,digest,P420,P422,cut_project,encode,synth,make_authored,make_synthetic)
from managed_native_vfr_stock import ACESCG,REC709,RATE,sec,settings,matrix
from managed_vfr_creative_stock import checked_refusal,pixels
from verified_vfr_stock import Kimo,file_sha

SCHEMA="kimo.verified-dpx-density-sequence.1"
W,H=128,80
START=12
FIRST=1001
PROFILE=dict(source_gamut=0,black_code=95,white_code=685,density_gamma=.6)


def density(c,profile):
    return 10.**((c.astype(np.float64)-profile["white_code"])*.002/profile["density_gamma"])


def codes_sha(c):
    return digest(c.astype("<u2").tobytes())


def code_frames(stock_mount,stock_speed):
    def author(stock):
        raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(stock),"-an",
            "-vf",f"scale={W}:{H}:flags=lanczos:in_range=tv:in_color_matrix=bt709:out_range=pc",
            "-filter_threads","1","-frames:v","1","-pix_fmt","rgb48le","-threads:v","1","-f","rawvideo","-"])
        rgb=np.frombuffer(raw,"<u2").reshape(H,W,3).astype(np.float64)/65535
        linear=np.where(rgb<.081,rgb/4.5,((rgb+.099)/1.099)**(1/.45))
        # Fixture-authoring-only declared positive exposure/lift. The 8-bit
        # original does not magically gain camera dynamic range or precision.
        scene=.02+1.45*linear
        c=np.rint(PROFILE["white_code"]+PROFILE["density_gamma"]/.002*np.log10(scene))
        assert c.min()>=0 and c.max()<=1023
        return c.astype("<u2")
    y,x=np.indices((H,W));n=(y*W+x)%1024
    control=np.stack([n,1023-n,(n*17)%1024],axis=2).astype("<u2")
    assert all(len(np.unique(control[...,i]))==1024 for i in range(3))
    return [author(stock_mount),author(stock_speed),control,control.copy()]


def author_dpx(path,c,endian):
    pf="gbrp10be" if endian=="big" else "gbrp10le"
    fmt=">u2" if endian=="big" else "<u2"
    raw=b"".join(np.ascontiguousarray(c[...,i],dtype=fmt).tobytes() for i in (1,2,0))
    d=bytearray(subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt",pf,
        "-s",f"{W}x{H}","-r","24","-i","-","-frames:v","1","-c:v","dpx","-pix_fmt",pf,
        "-threads:v","1","-f","image2pipe","-"],input=raw,capture_output=True,check=True).stdout)
    assert bytes(d[:4])==(b"SDPX" if endian=="big" else b"XPDS")
    # FFmpeg's generic encoder defaults to linear data; explicitly declare
    # our authored printing-density coding without changing any sample word.
    d[801]=1;d[802]=1
    path.write_bytes(d)
    assert np.array_equal(native_codes(path),c)


def native_codes(path):
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),
        "-frames:v","1","-pix_fmt","gbrp10le","-threads:v","1","-f","rawvideo","-"])
    planes=np.frombuffer(raw,"<u2").reshape(3,H,W)
    rgb=np.moveaxis(planes[[2,0,1]],0,-1)
    return rgb


def check_header(path,byte_order):
    b=path.read_bytes()
    order=">" if byte_order=="big" else "<"
    u16=lambda offset:struct.unpack_from(order+"H",b,offset)[0]
    u32=lambda offset:struct.unpack_from(order+"I",b,offset)[0]
    assert b[:4]==(b"SDPX" if byte_order=="big" else b"XPDS")
    assert b[8:12] in (b"V1.0",b"V2.0") and u32(16)==len(b)
    assert (u16(768),u16(770),u32(772),u32(776))==(0,1,W,H)
    assert list(b[800:804])==[50,1,1,10] and (u16(804),u16(806))==(1,0)
    assert u32(4)==u32(808)
    off=u32(4)
    # An independent physical packed-word check in addition to FFmpeg's
    # separate actual decoder: high bits R,G,B and two zero fill bits.
    packed=np.frombuffer(b[off:off+W*H*4],dtype=order+"u4").reshape(H,W)
    decoded=np.stack([packed>>22,(packed>>12)&1023,(packed>>2)&1023],axis=2).astype("<u2")
    assert np.all(packed&3==0) and np.array_equal(decoded,native_codes(path))
    return dict(version=b[8:12].decode(),byte_order=byte_order,offset=off,pixel_bytes=W*H*4,words_sha256=codes_sha(decoded),file_sha256=file_sha(path))


def fixture(folder,frames,profile):
    folder.mkdir()
    # Both byte orders, identical full-code control in two files.
    ends=["little","big","big","little"]
    rows=[]
    for i,c in enumerate(frames):
        p=folder/f"scan_A.{FIRST+i:06}.dpx"
        author_dpx(p,c,ends[i]);info=check_header(p,ends[i])
        rows.append(dict(frame=FIRST+i,file=p.name,bytes=p.stat().st_size,sha256=info["file_sha256"],
            native_rgb10_u16le_sha256=info["words_sha256"]))
    m=dict(schema=SCHEMA,width=W,height=H,rate={"num":RATE.numerator,"den":RATE.denominator},
        first_frame=FIRST,profile=profile,frames=rows)
    (folder/"manifest.json").write_text(json.dumps(m,indent=2)+"\n")
    return m


def linear_oracle(c,profile,gamut):
    rgb=density(c,profile)
    source=[REC709,REC2020,None,ACESCG][profile["source_gamut"]]
    rgb=rgb@matrix(source,REC709 if gamut==0 else ACESCG).T
    return np.concatenate([rgb,np.ones((H,W,1))],axis=2).astype(np.float32)


def setup(k,gamut):
    k.call("new_project",width=W,height=H,fps=float(RATE),render_quality="current")
    k.call("project_set",auto_motion_blur=0)
    k.call("set_color_pipeline",settings=settings(gamut))
    return k.call("add_track")["track_id"]


def import_dpx(k,dir,tr,start=START,dry=False):
    return k.call("ingest_verified_dpx_sequence",directory=str(dir),manifest_sha256=file_sha(dir/"manifest.json"),
        track_id=tr,record_start_frame=start,dry_run=dry)


def render(k,folder,gamut,frames,profile,start=START):
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(folder),start_frame=start,frame_count=len(frames),alpha_mode="straight")
    mp=folder/"manifest.json";assert r["manifest_sha256"]==file_sha(mp)
    m=json.loads(mp.read_text());rows=[]
    for i,(entry,c) in enumerate(zip(m["frames"],frames,strict=True)):
        path=folder/entry["file"];assert entry["frame"]==start+i and entry["sha256"]==file_sha(path)
        got=pixels(path,gamut,"straight",start+i)
        ref=linear_oracle(c,profile,gamut)
        rows.append(check(got,ref,entry["file"]))
    return rows


def reciprocal(k,folder,frames,endian,profile):
    r=k.call("export_verified_dpx_sequence",output_dir=str(folder),start_frame=START,frame_count=len(frames),
        profile=profile,byte_order=endian)
    mp=folder/"manifest.json";assert file_sha(mp)==r["manifest_sha256"]
    m=json.loads(mp.read_text())
    rows=[]
    for i,(row,original) in enumerate(zip(m["frames"],frames,strict=True)):
        path=folder/row["file"]
        info=check_header(path,endian);assert info["version"]=="V2.0"
        assert np.array_equal(native_codes(path),original),("reciprocal native code loss",endian,i)
        assert row["sha256"]==info["file_sha256"] and row["native_rgb10_u16le_sha256"]==codes_sha(original)
        rows.append(info)
    return rows


def malformed(dir,template,manifest,name,change,expected_reason,k,tr):
    case=dir/name;case.mkdir()
    original=template.read_bytes();b=bytearray(original);change(b)
    path=case/"bad.dpx";path.write_bytes(b)
    m=deepcopy(manifest);m["frames"]=[dict(frame=FIRST,file=path.name,bytes=path.stat().st_size,sha256=file_sha(path))]
    (case/"manifest.json").write_text(json.dumps(m))
    return checked_refusal(k,"ingest_verified_dpx_sequence",expected_reason,directory=str(case),manifest_sha256=file_sha(case/"manifest.json"),
        track_id=tr,record_start_frame=START)


def run(engine,out,src,manifest,frames):
    report={}
    with Kimo(str(engine)) as k:
        tr=setup(k,0)
        before=k.call("get_project")
        report["generic_unbound_refusal"]=checked_refusal(k,"import_media","unsupported image extension",
            path=str(src/manifest["frames"][0]["file"]))
        dry=import_dpx(k,src,tr,dry=True);assert dry["dry_run"] and k.call("get_project")==before
        r=import_dpx(k,src,tr)
        ids=[]
        for i,(row,receipt) in enumerate(zip(manifest["frames"],r["frames"],strict=True)):
            assert receipt["original_sha256"]==row["sha256"] and receipt["native_rgb10_u16le_sha256"]==codes_sha(frames[i])
            ids.append(receipt["asset_id"])
        report["rec709"]=render(k,out/"rec709",0,frames,PROFILE)
        assert report["rec709"][2]["rgba_sha256"]==report["rec709"][3]["rgba_sha256"]
        for end in ("big","little"):
            report["reciprocal_"+end]=reciprocal(k,out/("reciprocal-"+end),frames,end,PROFILE)
        inspect=k.call("inspect_color_pipeline")["media_input_contracts"]
        assert all(v["native_dpx"]["source_transfer"]=="explicit_printing_density_log" for v in inspect)
        k.call("set_color_pipeline",settings=settings(3))
        report["acescg"]=render(k,out/"acescg",3,frames,PROFILE)
        saved=out/"reviewed-dpx.kimo";k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text());assert doc["kimo"]["schema_version"]==33
        assert len(doc["editorial"]["verified_dpx"])==4
        k.call("load_project",path=str(saved))
        report["reopened"]=render(k,out/"reopened",3,frames,PROFILE)
        assert [x["rgba_sha256"] for x in report["reopened"]]==[x["rgba_sha256"] for x in report["acescg"]]
        # Content-equal relocated original is the only allowed replacement.
        dest=out/"relocated";dest.mkdir();new=dest/manifest["frames"][0]["file"]
        original=src/manifest["frames"][0]["file"];new.write_bytes(original.read_bytes())
        paths={ids[0]:str(new)}
        plan=k.call("plan_verified_media_relink",paths=paths)
        k.call("apply_verified_media_relink",paths=paths,plan_id=plan["plan_id"])
        offline=original.with_suffix(".offline")
        original.rename(offline)
        try:
            report["relocated"]=render(k,out/"relocated-render",3,frames,PROFILE)
            assert [x["rgba_sha256"] for x in report["relocated"]]==[x["rgba_sha256"] for x in report["acescg"]]
        finally:offline.rename(original)
        k.call("load_project",path=str(saved))
        package=out/"verified-package"
        packed=k.call("collect_verified_original_media",dest_dir=str(package))
        assert packed["verified_assets"]==4 and packed["manifest_sha256"]==file_sha(package/"verified_manifest.json")
        k.call("inspect_verified_project_package",directory=str(package),manifest_sha256=packed["manifest_sha256"])
        # The verified package contains exact originals, and loading its
        # relative paths must not fall back to the original source directory.
        src_offline=src.with_name(src.name+"-offline")
        src.rename(src_offline)
        try:
            k.call("open_verified_project_package",directory=str(package),manifest_sha256=packed["manifest_sha256"])
            report["portable_package"]=render(k,out/"package-render",3,frames,PROFILE)
            assert [x["rgba_sha256"] for x in report["portable_package"]]==[x["rgba_sha256"] for x in report["acescg"]]
            k.call("load_project",path=str(package/"project.kimo"))
            report["portable_relative_reload"]=render(k,out/"package-relative-reload",3,frames,PROFILE)
            assert [x["rgba_sha256"] for x in report["portable_relative_reload"]]==[x["rgba_sha256"] for x in report["acescg"]]
        finally:src_offline.rename(src)
        k.call("load_project",path=str(saved))
        refuse=report["refusals"]={}
        bad=deepcopy(doc);bad["kimo"]["schema_version"]=32;path=out/"downgraded.kimo";path.write_text(json.dumps(bad))
        refuse["schema_downgrade"]=checked_refusal(k,"load_project","schema_version 33",path=str(path))
        refuse["unmanaged"]=checked_refusal(k,"set_color_pipeline","verified DPX requires",settings={"enabled":False})
        refuse["raster_change"]=checked_refusal(k,"project_set","raster or exact record clock",width=130)
        refuse["rate_change"]=checked_refusal(k,"project_set","raster or exact record clock",fps=25)
        refuse["input_override"]=checked_refusal(k,"set_clip_input_color","generic input-color override",
            clip_id=r["frames"][0]["clip_id"],gamut=1,transfer=8)
        # A same-stat original rewrite cannot replace an existing master or
        # publish the staged sequence. This uses the actually rendered/warm
        # source, not a fresh unpinned path.
        master=out/"existing-master.exr"
        k.call("render_float_exr",time=sec(START),path=str(master));old_sha=file_sha(master)
        old=original.read_bytes();st=original.stat();changed=bytearray(old);changed[-1]^=1
        try:
            original.write_bytes(changed);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
            refuse["same_stat_reopen"]=checked_refusal(k,"load_project","content identity",path=str(saved))
            refuse["same_stat_master"]=checked_refusal(k,"render_float_exr","content identity",time=sec(START),path=str(master))
            refuse["same_stat_sequence"]=checked_refusal(k,"export_scene_linear_exr_sequence","content identity",
                dest_dir=str(out/"unpublished"),start_frame=START,frame_count=1,alpha_mode="associated")
            assert file_sha(master)==old_sha and not (out/"unpublished").exists()
        finally:original.write_bytes(old);os.utime(original,ns=(st.st_atime_ns,st.st_mtime_ns))
        refuse["transparent_gap"]=checked_refusal(k,"export_verified_dpx_sequence","opaque",
            output_dir=str(out/"transparent-gap"),start_frame=START-1,frame_count=1,profile=PROFILE,byte_order="big")
        assert not (out/"transparent-gap").exists()
        empty=k.call("add_track")["track_id"];mut=out/"malformed";mut.mkdir()
        template=src/manifest["frames"][0]["file"] # little-endian
        def write16(b,o,v):struct.pack_into("<H",b,o,v)
        def write32(b,o,v):struct.pack_into("<I",b,o,v)
        for name,edit,reason in [
            ("reverse_orientation",lambda b:write16(b,768,1),"orientation"),
            ("multiple_elements",lambda b:write16(b,770,2),"one bounded"),
            ("wrong_descriptor",lambda b:b.__setitem__(800,51),"RGB descriptor"),
            ("packed_method",lambda b:write16(b,804,0),"method-A"),
            ("rle",lambda b:write16(b,806,1),"uncompressed"),
            ("transfer_tag",lambda b:b.__setitem__(801,2),"printing-density transfer"),
            ("color_tag",lambda b:b.__setitem__(802,2),"colorimetric"),
            ("range",lambda b:write32(b,784,64),"reference code range"),
            ("overlap_data",lambda b:write32(b,4,1000),"header lengths or data offset"),
            ("wrong_element_offset",lambda b:write32(b,808,4),"exact file image offset"),
            ("file_length",lambda b:write32(b,16,len(b)+1),"file length"),
            ("padding_bits",lambda b:b.__setitem__(struct.unpack_from("<I",b,808)[0],b[struct.unpack_from("<I",b,808)[0]]|1),"padding bits"),
        ]:refuse[name]=malformed(mut,template,manifest,name,edit,reason,k,empty)
        # A deliberate overexposure crosses the top code cell; no silently
        # clipped DPX master and no output directory may be published.
        k.call("set_color_pipeline",settings=settings(0))
        k.call("add_managed_linear_effect",clip_id=r["frames"][2]["clip_id"],kind="linear_grade",
            params={"exposure":10})
        refuse["overrange_export"]=checked_refusal(k,"export_verified_dpx_sequence","outside representable",
            output_dir=str(out/"overrange"),start_frame=START+2,frame_count=1,profile=PROFILE,byte_order="big")
        assert not (out/"overrange").exists()
    # Exact reciprocal source -> source-native reimport proves both physical
    # code identity and working scene-linear pixels with no generic fallback.
    with Kimo(str(engine)) as k:
        tr=setup(k,0);import_dpx(k,out/"reciprocal-big",tr)
        report["reciprocal_reimport"]=render(k,out/"reciprocal-reimport",0,frames,PROFILE)
        assert [x["rgba_sha256"] for x in report["reciprocal_reimport"]]==[x["rgba_sha256"] for x in report["rec709"]]
    return report


def signed_and_tie(engine,out,src,frames):
    profile=dict(PROFILE,source_gamut=1)
    # Explicit wide-native-primaries control. Its authored code words are
    # unchanged; negative Rec709 channels are a real gamut transform, not
    # a clipping error or claims about the stock camera primaries.
    manifest=fixture(out/"wide-source",frames,profile)
    report={}
    with Kimo(str(engine)) as k:
        tr=setup(k,0);r=import_dpx(k,out/"wide-source",tr)
        report["signed_working"]=render(k,out/"wide-signed",0,frames,profile)
        assert report["signed_working"][2]["negative_rgb"]>0 and report["signed_working"][2]["overunity_rgb"]>0
        report["negative_export_refusal"]=checked_refusal(k,"export_verified_dpx_sequence","positive finite source-gamut",
            output_dir=str(out/"negative"),start_frame=START+2,frame_count=1,profile=PROFILE,byte_order="little")
        assert not (out/"negative").exists()
    # Actual engine record with exactly 2.0 positive linear channel values.
    # Choose explicit gamma so a code midpoint lies at that physical value.
    # The public reciprocal writer must refuse ambiguous F64 half-code rather
    # than silently decide a transcendentally rounded tie.
    still=out/"tie.kimopx"
    a=np.ones((H,W,4),dtype="<f4");a[...,:3]=2.
    still.write_bytes(b"KIMOPX01"+struct.pack("<II",W,H)+a.tobytes())
    tie_profile=dict(PROFILE,density_gamma=50.5*.002/math.log10(2.))
    with Kimo(str(engine)) as k:
        tr=setup(k,0);aid=k.call("import_media",path=str(still))["asset_id"]
        k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START),duration=sec(1))
        report["ambiguous_half_refusal"]=checked_refusal(k,"export_verified_dpx_sequence","ambiguous half-code boundary",
            output_dir=str(out/"ambiguous"),start_frame=START,frame_count=1,profile=tie_profile,byte_order="big")
        assert not (out/"ambiguous").exists()
    return report


def panel(out,codes):
    folder=out/"rec709";m=json.loads((folder/"manifest.json").read_text())
    panel=Image.new("RGB",(640,370),(18,21,26));draw=ImageDraw.Draw(panel)
    for i,name in enumerate(["CC0 Mount Hood","CC0 speedboat"]):
        start=START+i;got=pixels(folder/m["frames"][i]["file"],0,"straight",start)
        log=np.rint(codes[i].astype(float)/1023*255).astype("u1")
        rgb=got[...,:3].clip(0,1);srgb=np.where(rgb<=.0031308,rgb*12.92,1.055*rgb**(1/2.4)-.055)
        for j,im in enumerate([Image.fromarray(log),Image.fromarray(np.rint(srgb*255).astype("u1"))]):
            x=j*320;y=i*172
            panel.paste(im.resize((320,160)),(x,y))
            draw.text((x+4,y+161),name+(" | native DPX density codes" if j==0 else " | actual working-linear replay"),fill="white")
    draw.text((5,350),"Authored 10-bit log stock derivatives | actual native SDK EXR | display-only sRGB",fill="white")
    panel.save(out/"native-dpx-stock.png")


def handoff(engine,out):
    """Actual public semantic revision/locator handoff guard, not unit simulation."""
    saved=out/"reviewed-dpx.kimo";doc=json.loads(saved.read_text())
    new=deepcopy(doc);next(iter(new["editorial"]["verified_dpx"].values()))["profile"]["black_code"]+=1
    altered=out/"different-density-review.kimo";altered.write_text(json.dumps(new))
    with Kimo(str(engine)) as k:
        k.call("load_project",path=str(saved));tr=doc["tracks"][0]["id"]
        d=k.call("project_diff",a="current",b="file:"+str(altered))
        assert not d["identical"] and d["counts"]["changed"]==0 and d["editorial_changes"]["verified_dpx_interpretations"]
        r={"semantic_diff":d["editorial_changes"]}
        r["merge_refusal"]=checked_refusal(k,"project_merge","differing verified DPX",base="current",theirs="file:"+str(altered),dry_run=True)
        for tool,args in [("export_edl",{"track_id":tr,"path":str(out/"unsupported.edl")}),
                          ("export_reel_edl",{"track_id":tr,"reels":[],"path":str(out/"unsupported-reel.edl")}),
                          ("export_verified_otio",{"track_id":tr,"bindings":[]}),
                          ("export_timeline",{"format":"otio","path":str(out/"unsupported.otio")}),
                          ("export_aaf",{"format":"aaf","path":str(out/"unsupported.aaf")})]:
            r[tool]=checked_refusal(k,tool,"printing-density source interpretation",**args)
            if "path" in args:assert not Path(args["path"]).exists()
    return r


def legacy_inputs(folder):
    p8=folder/"legacy-v1.mp4";r8=make_synthetic(p8,96,64)
    p10=folder/"legacy-v2.mp4";r10=make_authored(p10,P422)
    ph=folder/"legacy-v3.mp4";rh=encode(ph,P420,96,64,synth(P420,96,64))
    return [(p8,"yuv420p",r8,False),(p10,P422,r10,False),(ph,P420,rh,True)]


def retained_legacy(path):
    """Read independently measured prior results after that exact binary is retired."""
    m=json.loads(path.read_text());rows=[]
    for row in m["fixtures"]:
        p=path.parent/row["file"];raw=path.parent/row["raw"]
        assert file_sha(p)==row["sha256"] and file_sha(raw)==row["raw_sha256"]
        data=raw.read_bytes()
        if row["hlg"]:
            n=row["frame_size"];assert n>0 and len(data)%n==0
            data=[data[i:i+n] for i in range(0,len(data),n)]
        rows.append((p,row["pf"],data,row["hlg"]))
    wire=(path.parent/"original_vfr_wire.json").read_bytes()
    assert len(wire)==m["wire_bytes"] and digest(wire)==m["wire_sha256"]
    return m,rows,wire


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("mount","speedboat","engine","legacy-engine","legacy-proof","out"):
        ap.add_argument("--"+key,type=Path,required=key in ("mount","speedboat","out"))
    ap.add_argument("--fixtures-only",action="store_true")
    a=ap.parse_args()
    if not a.fixtures_only and not(a.engine and (a.legacy_engine or a.legacy_proof)):ap.error("candidate and accepted W35 engine or retained baseline required")
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    mount,speed=a.mount.resolve(),a.speedboat.resolve();assert file_sha(mount)==MT_SHA and file_sha(speed)==STOCK_SHA
    frames=code_frames(mount,speed)
    src=out/"source";manifest=fixture(src,frames,PROFILE)
    report={"openexr_sdk":OpenEXR.__version__,"fixtures_only":a.fixtures_only,"source_credit":"Mount Hood (Pastelitodepapa), speedboat (bellergy), CC0; independently authored 10-bit density derivatives, not new camera precision",
        "input_manifest":manifest}
    if a.legacy_engine:
        old=a.legacy_engine.resolve();report["legacy_engine_sha256"]=file_sha(old)
        with Kimo(str(old)) as k:
            assert "ingest_verified_dpx_sequence" not in {v["name"] for v in k.tools()}
        old_inputs=legacy_inputs(out)
        old_wire,old_cmp=cut_project(old,out/"legacy-baseline",old_inputs)
    elif a.legacy_proof:
        baseline,old_inputs,old_wire=retained_legacy(a.legacy_proof.resolve())
        report["legacy_engine_sha256"]=baseline["legacy_engine_sha256"]
        report["retained_legacy_proof_sha256"]=file_sha(a.legacy_proof)
        old_cmp=baseline["comparison"]
    if not a.fixtures_only:
        engine=a.engine.resolve();report["engine_sha256"]=file_sha(engine);assert report["engine_sha256"]!=report["legacy_engine_sha256"]
        report["native"]=run(engine,out,src,manifest,frames)
        report["signed_and_quantizer"]=signed_and_tie(engine,out,src,frames)
        report["editorial_handoff"]=handoff(engine,out)
        if a.legacy_engine:
            with Kimo(str(old)) as k:
                report["old_reader_refusal"]=checked_refusal(k,"load_project","schema_version 33 is newer",path=str(out/"reviewed-dpx.kimo"))
        else:
            # Refusal measured on the earlier integrated schema33 DPX save,
            # with same new required field; no claim of a second old run.
            assert json.loads((out/"reviewed-dpx.kimo").read_text())["kimo"]["schema_version"]==33
            report["old_reader_refusal_retained"]=baseline["old_reader_refusal"]
            report["old_reader_fixture_sha256"]=baseline["old_reader_fixture_sha256"]
        new_wire,new_cmp=cut_project(engine,out/"legacy-candidate",old_inputs)
        assert new_wire==old_wire and [x["rgba_sha256"] for x in new_cmp]==[x["rgba_sha256"] for x in old_cmp]
        report["legacy_exact"]={"wire_sha256":digest(new_wire),"wire_bytes":len(new_wire),
            "complete_rgba_bytes":sum(x["rgba_bytes"] for x in new_cmp),"frames":new_cmp}
        panel(out,frames)
    f=out/"proof.json";f.write_text(json.dumps(report,indent=2)+"\n")
    print("native DPX proof SHA256",file_sha(f),flush=True)

if __name__=="__main__":main()

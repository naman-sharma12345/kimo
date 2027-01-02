"""W42 actual standard AAF edited return, independently authorized native stock and technical PCM.
Run only on the exact linked candidate; author, edit, leave current source immutable,
independently verify actual CFB graph, reserialize into fresh standard pyaaf2 file,
relocate and reingest, verify every native FLOAT32 word and every PCM sample.
"""
import argparse
import json
import shutil
import threading
import time
from pathlib import Path

import aaf2
import OpenEXR
from PIL import Image, ImageDraw
import numpy as np

from verified_foreign_aaf_av_stock import (
    W,H,N,APF,START,COUNT,TC,ROWS,P422,author_video,author_wav,author_aaf,params,
    reject,image,pcm,mutate,oracle_native,expected,Kimo,KimoError,file_sha,sha,
)

# Independently authored expected result of native operations below. Record
# starts are sequence-relative; PCM offsets are not rounded to picture frames.
RETURN_START=8
RETURN_TC=250123
RETURN_ROWS=[
    (0,1,(0,4),(0,4*APF+17)),
    (1,1,None,None),
    (2,3,(1,4),(1,3*APF+93)),
    (5,2,None,None),
    (7,2,(0,10),(0,8*APF+7)),
    (9,1,None,None),
]
SUBSET_ROWS=[(0,2,(0,3),(0,3*APF+17))]

def typename(obj):return obj.classdef.class_name

def obj_sig(obj, skip_locator=False):
    """Independent semantic source-graph signature, not CFB local directory names.
    Hash the data-property payload bytes exactly; weak definitions resolve by
    authoritative SDK identity and strong objects recurse.
    """
    fields={}
    for p in obj.properties():
        if skip_locator and typename(obj)=="NetworkLocator" and p.name=="URLString":continue
        kind=type(p).__name__
        if kind=="StrongRefProperty":
            fields[p.name]=obj_sig(p.value,skip_locator)
        elif kind in ("StrongRefVectorProperty","StrongRefSetProperty"):
            fields[p.name]=[obj_sig(v,skip_locator) for v in p.value]
        elif kind=="WeakRefProperty":
            fields[p.name]=(typename(p.value),str(p.value.auid))
        elif kind=="Property":
            fields[p.name]=p.data.hex()
        else:raise AssertionError((typename(obj),p.name,kind))
    return [typename(obj),fields]

def physical(path):
    with aaf2.open(str(path),"r") as f:
        mobs=list(f.content.mobs)
        comp=next(m for m in mobs if typename(m)=="CompositionMob")
        return (
            comp["MobID"].data.hex(),
            {m["MobID"].data.hex():obj_sig(m,True) for m in mobs if typename(m)!="CompositionMob"},
            [obj_sig(x) for x in f.header["IdentificationList"]],
        )

def sdk_verify(path,rows,mappings,receipt,original_graph,original_authors=None):
    """Read actual standard physical SourceClip/Filler through official SDK APIs."""
    n=sum(r[1] for r in rows)
    used={mapping_idx for _,_,v,s in rows if v is not None for mapping_idx in (v[0],s[0]+2)}
    id_source={mappings[i]["file_mob_id"] for i in used}
    id_master={mappings[i]["master_id"] for i in used}
    by_id={s["file_mob_id"]:s for s in receipt["sources"]}
    cid,source_graph,authors=physical(path)
    assert cid==receipt["returned_composition_mob_id"]
    assert source_graph=={key:original_graph[key] for key in id_source|id_master}
    if original_authors is not None:
        assert len(authors)==len(original_authors)+1 and authors[:-1]==original_authors
    with aaf2.open(str(path),"r") as f:
        assert len(f.content.essencedata)==0 and len(f.content.mobs)==1+2*len(used)
        comp=next(m for m in f.content.mobs if typename(m)=="CompositionMob")
        assert comp.name==receipt["returned_composition_name"] and len(comp.slots)==3
        tc,pic,snd=comp.slots
        assert tc.slot_id==11 and tc.edit_rate==25 and tc.segment.start==receipt["composition_timecode_start_frames"]
        assert tc.segment.length==n and tc.segment["FPS"].value==25 and not tc.segment["Drop"].value
        if original_authors is not None:
            ident=f.header["IdentificationList"][-1]
            assert ident["ProductName"].value==ident["CompanyName"].value=="kimo"
            assert ident["GenerationAUID"].data.hex()==receipt["new_identification_generation_auid"]
        for slot,unit,t,sk in ((pic,1,4,2),(snd,APF,7,3)):
            assert slot.edit_rate==(25 if sk==2 else 48000)
            assert slot["PhysicalTrackNumber"].value==t and slot.segment.length==n*unit
            assert len(slot.segment.components)==len(rows)
            cursor=0
            for item,row in zip(slot.segment.components,rows,strict=True):
                off,count,v,s=row;assert off==cursor and item.length==count*unit;cursor+=count
                cut=row[sk]
                if cut is None:assert typename(item)=="Filler";continue
                source_idx=cut[0]+(0 if sk==2 else 2);mp=mappings[source_idx]
                assert typename(item)=="SourceClip" and item.start==cut[1] and item.slot.slot_id==9
                assert item.mob["MobID"].data.hex()==mp["master_id"]
                source=item.slot.segment.mob;fid=source["MobID"].data.hex()
                assert fid==mp["file_mob_id"] and source.slots[0].slot_id==5
                assert source.slots[1].segment.start==mp["source_tc"]
                r=by_id[fid];loc=source.descriptor["Locator"].value[0]["URLString"].value
                assert loc==r["relative_path"]=="media/"+r["sha256"]+"-"+fid+(".mp4" if sk==2 else ".wav")
                assert r["sha256"]==mp["sha256"] and r["source_timecode_start_frames"]==mp["source_tc"]
                assert file_sha(path.parent/loc)==r["sha256"]
    return {"standard_composition_mob_id":cid,"used_sources":len(used),"mobs":1+2*len(used),"rows":len(rows)}

def sdk_reserialize(path,target):
    # A fresh standard file created by pyaaf2, not a byte copy or JSON
    # translation. Independent SDK traverses and writes the complete source
    # graph and CompositionMob references into its own physical CFB.
    with aaf2.open(str(path),"r") as src,aaf2.open(str(target),"w") as dst:
        dst.dictionary.update(src.dictionary)
        cache=set()
        for m in src.content.mobs:
            dst.content.mobs.append(m.copy(root=dst,classdef_cache=cache))
    assert file_sha(path)!=file_sha(target)

def oracle(rows,native_frames,q):
    n=sum(r[1] for r in rows)
    pic=[np.zeros((H,W,4),np.float32) for _ in range(n)]
    au=np.zeros((n*APF,2),np.int64)
    for off,count,v,s in rows:
        if v is None:continue
        for t in range(count):
            pic[off+t]=expected(oracle_native(native_frames[v[0]][v[1]+t],P422,W,H),0)
        au[off*APF:(off+count)*APF]=q[s[0]][s[1]:s[1]+count*APF]
    return pic,au

def prove_render(k,dest,start,pics,audio):
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=start,frame_count=len(pics),alpha_mode="straight")
    assert r["manifest_sha256"]==file_sha(dest/"manifest.json")
    m=json.loads((dest/"manifest.json").read_text());assert len(m["frames"])==len(pics)
    pairs=[image(dest/f["file"],v) for f,v in zip(m["frames"],pics,strict=True)]
    return [p[0] for p in pairs],[p[1] for p in pairs],pcm(k,"mix",audio,start/25,"post_mix")

def expect_graph_receipt(bundle,r,rows,mappings,original_aaf,record):
    m=json.loads((bundle/"manifest.json").read_text())
    assert r["aaf_sha256"]==file_sha(bundle/"edited-return.aaf")==m["returned_aaf_sha256"]
    assert r["manifest_sha256"]==file_sha(bundle/"manifest.json")
    assert file_sha(bundle/"original-review.aaf")==file_sha(original_aaf)==m["input_original_aaf_sha256"]
    assert m["returned_composition_mob_id"]!=m["input_original_composition_mob_id"]
    assert m["record_start_frame"]==record and m["composition_frame_count"]==sum(x[1] for x in rows)
    assert m["record_out_exclusive_frame"]==record+sum(x[1] for x in rows)
    assert not m["project_changed"] and not m["unsupported_effects_omitted"] and m["all_reviewed_originals_copied_including_unused"]
    assert len(m["sources"])==4
    used={j for _,_,v,s in rows if v is not None for j in (v[0],s[0]+2)}
    for x in m["sources"]:
        idx=next(i for i,v in enumerate(mappings) if v["file_mob_id"]==x["file_mob_id"])
        assert (idx in used)==x["used_in_return"]
        assert x["sha256"]==mappings[idx]["sha256"]==file_sha(bundle/x["relative_path"])
        assert x["bytes"]==(bundle/x["relative_path"]).stat().st_size
        assert x["native_rate"]==(25 if idx<2 else 48000)
    for rr,row in zip(m["rows"],rows,strict=True):
        off,n,v,s=row
        assert (rr["record_start_frame"],rr["frame_count"],rr["filler"])==(off,n,v is None)
        if v is not None:
            assert rr["actual_project_start_frame"]==record+off
            assert rr["picture"]["file_mob_id"]==mappings[v[0]]["file_mob_id"] and rr["picture"]["source_start_frame"]==v[1]
            assert rr["sound"]["file_mob_id"]==mappings[s[0]+2]["file_mob_id"] and rr["sound"]["source_start_sample"]==s[1]
    return m

def returned_mappings(bundle,m):
    return [dict(file_mob_id=s["file_mob_id"],file_slot_id=s["file_slot_id"],path=str(bundle/s["relative_path"]),sha256=s["sha256"],role=s["role"]) for s in m["sources"] if s["used_in_return"]]

def competing_destination(k,out,args):
    dest=out/"competing-destination";existing=list(out.glob(".kimo-op1a-*"))
    stop=threading.Event();inserted=threading.Event();fail=[]
    def create():
        try:
            deadline=time.monotonic()+8
            while not stop.is_set() and time.monotonic()<deadline:
                if any(p not in existing for p in out.glob(".kimo-op1a-*")):
                    dest.mkdir();(dest/"owner.txt").write_bytes(b"competing publisher owns this")
                    inserted.set();return
                time.sleep(.0005)
        except BaseException as e:fail.append(repr(e))
    th=threading.Thread(target=create);th.start()
    try:ref=reject(k,"export_verified_edited_aaf_av",None,**(args|{"dest_dir":str(dest)}))
    finally:stop.set();th.join()
    assert not fail and inserted.is_set() and (dest/"owner.txt").read_bytes()==b"competing publisher owns this"
    assert not (dest/"edited-return.aaf").exists()
    return ref

def late_stage_attack(k,out,args,kind):
    """Controlled same-process staging adversary; no user files are touched."""
    dest=out/("stage-"+kind+"-refused");existing=set(out.glob(".kimo-op1a-*"))
    stop=threading.Event();inserted=threading.Event();failure=[]
    def alter():
        try:
            deadline=time.monotonic()+12
            while not stop.is_set() and time.monotonic()<deadline:
                stages=[d for d in out.glob(".kimo-op1a-*") if d not in existing]
                if stages:
                    stage=stages[0]
                    if kind=="extra":
                        (stage/"unreviewed-extra.bin").write_bytes(b"not an admitted member")
                        inserted.set();return
                    manifest=stage/"manifest.json"
                    if manifest.is_file() and manifest.stat().st_size>100:
                        old=mutate(manifest,0,b"[")
                        assert old==b"{",old
                        inserted.set();return
                time.sleep(.0005)
        except BaseException as e:failure.append(repr(e))
    th=threading.Thread(target=alter);th.start()
    try:
        ref=reject(k,"export_verified_edited_aaf_av",None,**(args|{"dest_dir":str(dest)}))
    finally:stop.set();th.join()
    assert not failure and inserted.is_set() and not dest.exists()
    return ref


def authored_appearance_refusals(k,out,args,want_pic,selected):
    # Actual authored shared clip/timeline graph using native grade tools.
    graph="reviewed-return-grade";node="actual-inversion";clip=selected["picture"]["clip_id"]
    k.call("create_shared_grade_graph",id=graph)
    k.call("add_node",shared_graph_id=graph,node_id=node,kind="grade",effect_kind="invert")
    k.call("set_grade_output",shared_graph_id=graph,node_id=node)
    # The reviewed original-native AAF source profile itself refuses
    # active scoped grades, before any unrepresentable AAF return exists.
    # Assert actual typed mutation refusal and unchanged current project.
    scoped=reject(k,"bind_shared_grade_graphs","original-native VFR",clip_id=clip,graphs=[graph])
    scopes=k.call("inspect_grade_scopes")["scopes"];scopes["timeline"]=[graph]
    timeline=reject(k,"set_grade_scopes","original-native VFR",scopes=scopes)
    k.call("remove_shared_grade_graph",id=graph)
    # A muted external matte consumer can still hide its source in Kimo's
    # top-level compositor. A cut-only return must refuse this visibility
    # change rather than reintroduce the hidden original picture.
    tid=k.call("add_track",name="Muted matte consumer")["track_id"]
    solid=k.call("add_clip",track_id=tid,source_type="solid",color=[.2,.4,.8],start=10/25,duration=3/25)["clip_id"]
    k.call("set_track",track_id=tid,muted=True)
    visible=out/"muted-overlay-native.exr";k.call("render_float_exr",time=10/25,path=str(visible))
    with OpenEXR.File(str(visible),separate_channels=True) as f:
        got=np.stack([f.channels()[ch].pixels for ch in "RGBA"],axis=2).astype("<f4")
    assert np.any(got[...,:3].view("<u4")!=want_pic[2][...,:3].view("<u4"))
    muted_picture=reject(k,"export_verified_edited_aaf_av","extra picture/sound",**(args|{"dest_dir":str(out/"muted-visible-layer-refused")}))
    k.call("set_property",clip_id=solid,property="opacity",value=0.)
    extra={}
    before=k.call("get_project")
    try:
        k.call("set_track_matte",clip_id=solid,matte_clip_id=clip,mode="alpha",hide_source=True)
    except KimoError as e:
        assert "native" in str(e).lower() and ("matte" in str(e).lower() or "reference" in str(e).lower() or "picture clip" in str(e).lower()),str(e)
        assert k.call("get_project")==before
        visibility={"command":"set_track_matte","code":e.code,"reason":str(e)}
    else:
        hidden=out/"hidden-picture-native.exr";before=k.call("get_project")
        try:
            k.call("render_float_exr",time=10/25,path=str(hidden))
        except KimoError as e:
            assert "native" in str(e).lower() and ("matte" in str(e).lower() or "source" in str(e).lower() or "cache" in str(e).lower()),str(e)
            assert k.call("get_project")==before and not hidden.exists()
            extra["hidden-native-render-refused"]={"command":"render_float_exr","code":e.code,"reason":str(e)}
        else:
            # render_float_exr is the ordinary opaque-background render,
            # whereas the explicit sequence export supports straight alpha.
            black=np.zeros((H,W,4),dtype=np.float32);black[...,3]=1.
            image(hidden,black)
            transparent=out/"hidden-picture-straight"
            k.call("export_scene_linear_exr_sequence",dest_dir=str(transparent),start_frame=10,frame_count=1,alpha_mode="straight")
            image(transparent/"frame_00000010.exr",np.zeros((H,W,4),dtype=np.float32))
        visibility=reject(k,"export_verified_edited_aaf_av","hidden picture",**(args|{"dest_dir":str(out/"hidden-picture-refused")}))
    k.call("delete_track",track_id=tid)
    return {"authored-shared-clip-grade":scoped,"authored-timeline-grade":timeline,"muted-but-visible-picture-layer":muted_picture,"hidden-matte-source":visibility}|extra


def duplicate_physical_sources(k,out,native_frames,q,relocated_original):
    # Equal byte streams are not equal file-mob identities. Actual second
    # foreign source uses an independently authored MobID/source timecode
    # but exact same stock file bytes at another reviewed path.
    fixture=out/"equal-content-physical-identity";fixture.mkdir()
    pics=[fixture/"first.mp4",fixture/"second.mp4"]
    audio=[fixture/"first.wav",fixture/"second.wav"]
    for dest,src in zip([*pics,*audio],[relocated_original/"mount.mp4",relocated_original/"mount.mp4",relocated_original/"dialogue-one.wav",relocated_original/"dialogue-one.wav"],strict=True):
        shutil.copyfile(src,dest)
    doc=fixture/"foreign.aaf";mapping,_=author_aaf(doc,pics,audio)
    assert mapping[0]["sha256"]==mapping[1]["sha256"] and mapping[2]["sha256"]==mapping[3]["sha256"]
    assert mapping[0]["file_mob_id"]!=mapping[1]["file_mob_id"] and mapping[2]["file_mob_id"]!=mapping[3]["file_mob_id"]
    assert mapping[0]["source_tc"]!=mapping[1]["source_tc"] and mapping[2]["source_tc"]!=mapping[3]["source_tc"]
    _,graph,authors=physical(doc)
    native=fixture/"native";k.call("ingest_verified_foreign_aaf_av_edit",**params(doc,native,mapping))
    m=json.loads((native/"manifest.json").read_text());k.call("load_project",path=str(native/"project.kimo"))
    bundle=fixture/"returned"
    args=dict(original_aaf_asset_id=m["original_aaf_asset_id"],picture_track_id=m["placement"]["picture_track_id"],sound_track_id=m["placement"]["sound_track_id"],record_start_frame=START,
        frame_count=COUNT,composition_timecode_start_frames=350243,composition_name="Distinct file identities equal content",dest_dir=str(bundle))
    r=k.call("export_verified_edited_aaf_av",**args);receipt=expect_graph_receipt(bundle,r,ROWS,mapping,doc,START)
    sd=sdk_verify(bundle/"edited-return.aaf",ROWS,mapping,receipt,graph,authors)
    paths=[x["relative_path"] for x in receipt["sources"]];assert len(set(paths))==4
    assert all((bundle/x).is_file() for x in paths)
    reingested=fixture/"reingested";fresh=k.call("ingest_verified_foreign_aaf_av_edit",source_aaf=str(bundle/"edited-return.aaf"),source_aaf_sha256=file_sha(bundle/"edited-return.aaf"),
        sources=returned_mappings(bundle,receipt),dest_dir=str(reingested),record_start_frame=0)
    assert fresh["linked_pairs"]==3
    want_img,want_audio=oracle(ROWS,[native_frames[0],native_frames[0]],[q[0],q[0]])
    k.call("load_project",path=str(reingested/"project.kimo"))
    frames,_,mix=prove_render(k,fixture/"actual-native-frames",0,want_img,want_audio)
    return {"sdk":sd,"aaf_sha256":file_sha(bundle/"edited-return.aaf"),"distinct_actual_source_paths":paths,"two_equal_sha_pairs":True,"native_frames":frames,"pcm":mix}


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","out","mount","speed"):p.add_argument("--"+key,type=Path,required=True)
    p.add_argument("--require-aaf-dissolve",action="store_true")
    a=p.parse_args()
    for key,value in vars(a).items():
        if isinstance(value,Path):setattr(a,key,value.resolve())
    out=a.out;out.mkdir(parents=True,exist_ok=False)
    orig=out/"independent-sources";orig.mkdir()
    pic_files=[orig/"mount.mp4",orig/"speed.mp4"];audio_files=[orig/"dialogue-one.wav",orig/"dialogue-two.wav"]
    native_frames=[author_video(s,t) for s,t in zip((a.mount,a.speed),pic_files)]
    q,_=zip(*(author_wav(t,i) for i,t in enumerate(audio_files)))
    source=orig/"foreign-editor.aaf";mapping,old_comp=author_aaf(source,pic_files,audio_files)
    _,orig_graph,orig_authors=physical(source)
    originals={str(x):file_sha(x) for x in [source,*pic_files,*audio_files]}
    native=out/"native-edit";negative={}
    want_pic,want_pcm=oracle(RETURN_ROWS,native_frames,q)
    with Kimo(str(a.engine)) as k:
        r=k.call("ingest_verified_foreign_aaf_av_edit",**params(source,native,mapping))
        assert r["project_schema"]==38
        m=json.loads((native/"manifest.json").read_text())
        project=native/"project.kimo";k.call("load_project",path=str(project))
        active=[x for x in m["rows"] if not x["filler"]];assert len(active)==3
        gid=[x["link"]["group_id"] for x in active]
        args=dict(original_aaf_asset_id=m["original_aaf_asset_id"],picture_track_id=m["placement"]["picture_track_id"],sound_track_id=m["placement"]["sound_track_id"],record_start_frame=RETURN_START,
                  frame_count=len(want_pic),composition_timecode_start_frames=RETURN_TC,composition_name="Kimo independently verified editorial return",dest_dir=str(out/"return"))
        if a.require_aaf_dissolve:
            da=dict(left_clip_id=active[1]["picture"]["clip_id"],right_clip_id=active[2]["picture"]["clip_id"],before_frames=1,after_frames=1)
            dp=k.call("plan_verified_picture_dissolve",**da)
            k.call("apply_verified_picture_dissolve",**da,expected_plan_sha256=dp["plan_sha256"])
            negative["active-native-aaf-dissolve"]=reject(k,"export_verified_edited_aaf_av","dissolv",**(args|{"dest_dir":str(out/"refused-dissolve")}))
            assert not (out/"refused-dissolve").exists()
            k.call("clear_verified_picture_dissolve",right_clip_id=da["right_clip_id"])
        for group,kind,delta in [(gid[0],"trim_head",1),(gid[1],"slip",-1),(gid[1],"trim_tail",-1),(gid[2],"move",1)]:
            k.call("edit_linked_av",group_id=group,kind=kind,delta_frames=delta)
        actual={g["group_id"]:g for g in k.call("inspect_av_links")["groups"]}
        for i,(lo,hi,pin,ain) in enumerate([(7,9,3*APF,3*APF+17),(10,13,4*APF,3*APF+93),(15,17,10*APF,8*APF+7)]):
            members=actual[gid[i]]["members"]
            for v in members:
                assert (v["start_tick"],v["end_tick"],v["source_in_tick"])==(lo*APF,hi*APF,pin if v["picture"] else ain)
        k.call("save_project",path=str(project));k.call("load_project",path=str(project))
        current,thumbs,mix=prove_render(k,out/"live-native-frames",RETURN_START,want_pic,want_pcm)
        print("Full live native edited source words and recorder sample offsets exact",flush=True)
        before=k.call("get_project");r=k.call("export_verified_edited_aaf_av",**args)
        assert k.call("get_project")==before and r["project_changed"] is False
        bundle=out/"return";receipt=expect_graph_receipt(bundle,r,RETURN_ROWS,mapping,source,RETURN_START)
        sdk=sdk_verify(bundle/"edited-return.aaf",RETURN_ROWS,mapping,receipt,orig_graph,orig_authors)
        print("Actual Kimo standard AAF reopened by independent pyaaf2 with exact source MobIDs/slots/descriptors/TC and 6 paired rows",flush=True)
        # Return a smaller record range: only one original A/V source pair is
        # used in the standard graph, but original source closure stays complete.
        sub=out/"subset";sa=args|{"record_start_frame":7,"frame_count":2,"composition_timecode_start_frames":470123,"composition_name":"Kimo exact reviewed subset","dest_dir":str(sub)}
        rr=k.call("export_verified_edited_aaf_av",**sa)
        sm=expect_graph_receipt(sub,rr,SUBSET_ROWS,mapping,source,7)
        assert rr["used_sources"]==2 and rr["original_sources"]==4 and rr["composition_mob_id"]!=r["composition_mob_id"]
        subset_sdk=sdk_verify(sub/"edited-return.aaf",SUBSET_ROWS,mapping,sm,orig_graph,orig_authors)
        # Occupied path must survive; actual unsupported creative changes must
        # not be silently flattened, and same-stat pinned originals must fail.
        old_sha=file_sha(bundle/"edited-return.aaf")
        negative["existing-output"]=reject(k,"export_verified_edited_aaf_av","already exists",**args)
        negative["range-outside-record"]=reject(k,"export_verified_edited_aaf_av","extent",**(args|{"frame_count":40,"dest_dir":str(out/"range-refused")}))
        k.call("set_property",clip_id=active[1]["picture"]["clip_id"],property="opacity",value=.75)
        negative["authored-picture-opacity"]=reject(k,"export_verified_edited_aaf_av","unsupported",**(args|{"dest_dir":str(out/"opacity-refused")}))
        k.call("undo")
        negative.update(authored_appearance_refusals(k,out,args,want_pic,active[1]))
        # Track mute is audio-only. With BOTH reviewed tracks muted, the
        # selected native picture is still actually drawn. Its parent
        # immutable AAF graph must therefore remain in the picture closure.
        for tid in (args["picture_track_id"],args["sound_track_id"]):
            k.call("set_track",track_id=tid,muted=True)
        muted_picture=out/"selected-picture-track-muted-native.exr"
        k.call("render_float_exr",time=10/25,path=str(muted_picture))
        muted_metrics,_=image(muted_picture,want_pic[2])
        assert muted_metrics["sha256"]==current[2]["sha256"]
        muted_sha=file_sha(muted_picture);parent=native/"source.aaf";at=parent.stat().st_size-100
        with parent.open("rb") as f:f.seek(at);byte=f.read(1)
        saved=mutate(parent,at,bytes([byte[0]^1]))
        try:
            negative["muted-picture-stale-original-aaf"]=reject(k,"render_float_exr",None,time=10/25,path=str(muted_picture))
            assert file_sha(muted_picture)==muted_sha
        finally:mutate(parent,at,saved)
        for tid in (args["picture_track_id"],args["sound_track_id"]):
            k.call("set_track",track_id=tid,muted=False)
        for key,path in [("same-stat-original-aaf",native/"source.aaf"),("same-stat-picture-source",native/next(x["relative_path"] for x in m["sources"] if x["explicit_role"]==mapping[0]["role"])),("same-stat-pcm-source",native/next(x["relative_path"] for x in m["sources"] if x["explicit_role"]==mapping[2]["role"]))]:
            at=path.stat().st_size-100
            with path.open("rb") as f:f.seek(at);byte=f.read(1)
            saved=mutate(path,at,bytes([byte[0]^1]))
            try:negative[key]=reject(k,"export_verified_edited_aaf_av",None,**(args|{"dest_dir":str(out/(key+"-refused"))}))
            finally:mutate(path,at,saved)
            assert not (out/(key+"-refused")).exists()
        negative["competing-publication"]=competing_destination(k,out,args)
        negative["unexpected-staged-member"]=late_stage_attack(k,out,args,"extra")
        negative["changed-actual-staged-manifest"]=late_stage_attack(k,out,args,"manifest")
        assert file_sha(bundle/"edited-return.aaf")==old_sha and {f:file_sha(Path(f)) for f in originals}==originals
        # Independently move the returned portable package away from all
        # original workstation paths. Rewrite its exact standard Mob graph
        # into a completely new SDK-authored AAF, then re-admit the actual file.
        relocated=out/"portable-return-relocated";bundle.rename(relocated);bundle=relocated
        sdk_path=bundle/"independent-sdk-reserialized.aaf"
        sdk_reserialize(bundle/"edited-return.aaf",sdk_path)
        reserialized=sdk_verify(sdk_path,RETURN_ROWS,mapping,receipt,orig_graph)
        orig.rename(out/"original-workstation-offline")
        reingest=out/"reconformed-return";next_start=2
        ir=k.call("ingest_verified_foreign_aaf_av_edit",source_aaf=str(sdk_path),source_aaf_sha256=file_sha(sdk_path),sources=returned_mappings(bundle,receipt),dest_dir=str(reingest),record_start_frame=next_start)
        assert ir["project_schema"]==38 and ir["linked_pairs"]==3 and ir["record_out_exclusive_frame"]==next_start+len(want_pic)
        k.call("load_project",path=str(reingest/"project.kimo"))
        returned,_,returned_mix=prove_render(k,out/"reingested-native-frames",next_start,want_pic,want_pcm)
        assert returned==current and returned_mix==mix
        rm=json.loads((reingest/"manifest.json").read_text());assert rm["composition"]["mob_id"]==receipt["returned_composition_mob_id"]
        source_pcm=[]
        for row,cut in zip(rm["rows"],RETURN_ROWS,strict=True):
            if cut[2] is None:continue
            idx,st=cut[3];clip=row["sound"]["clip_id"]
            for stage in ("source","post_filter"):source_pcm.append(pcm(k,"clip:"+clip,q[idx][st:st+cut[1]*APF],stage=stage))
        # Also re-admit the pruned standard subset, no irrelevant originals
        # supplied as mappings, and verify its full native picture/audio.
        subset_pic,subset_pcm=oracle(SUBSET_ROWS,native_frames,q)
        si=out/"reconformed-subset"
        k.call("ingest_verified_foreign_aaf_av_edit",source_aaf=str(sub/"edited-return.aaf"),source_aaf_sha256=file_sha(sub/"edited-return.aaf"),sources=returned_mappings(sub,sm),dest_dir=str(si),record_start_frame=0)
        k.call("load_project",path=str(si/"project.kimo"))
        subset_native,_,subset_mix=prove_render(k,out/"subset-native-frames",0,subset_pic,subset_pcm)
        duplicate=duplicate_physical_sources(k,out,native_frames,q,out/"original-workstation-offline")
    metrics={"engine_sha256":file_sha(a.engine),"source_stock_sha256":[file_sha(a.mount),file_sha(a.speed)],"source_aaf_sha256":originals[str(source)],"original_composition_mob_id":old_comp,
             "return_aaf_sha256":file_sha(bundle/"edited-return.aaf"),"sdk_reserialized_aaf_sha256":file_sha(sdk_path),"native_standard_aaf":sdk,"sdk_reserialized":reserialized,"subset":subset_sdk,"equal_content_distinct_identities":duplicate,
             "live_frames":current,"muted_selected_picture_verified":muted_metrics,"reingested_frames":returned,"subset_frames":subset_native,"mix":mix,"source_pcm":source_pcm,"subset_mix":subset_mix,"typed_refusals":negative,
             "all_source_hashes_preserved":True,"returned_full_rgba_f32_words_each_pass":sum(x["rgba_words"] for x in current),"signed_zero_bitwise":True,"output_competing_destination_preserved":True,
             "scope":"exact 25fps cut-only native 10-bit AVC + PCM24 stereo AAF; no transitions, color/mix/effects or rate conversion"}
    (out/"proof.json").write_text(json.dumps(metrics,indent=2))
    panel=Image.new("RGB",(1440,710),(15,18,24));d=ImageDraw.Draw(panel)
    d.text((32,22),"KIMO | W42 STANDARD AAF EDITED RETURN",fill="white")
    d.text((32,47),"Actual native FLOAT32 stock frames • independent exact native 25fps + sample offsets",fill=(182,209,229))
    for i,img in enumerate(thumbs):
        x=32+(i%5)*280;y=88+(i//5)*190
        panel.paste(img.resize((256,144)),(x,y));d.text((x,y+151),f"Record {RETURN_START+i}  |  "+("FILLER" if current[i]["empty_pixels"] else "Native picture"),fill="white")
    d.text((32,490),f"{len(current)} entire frames bit-exact in live and independent SDK re-admission; {mix['words']:,} exact neutral PCM words per mix",fill=(175,225,185))
    d.text((32,526),"Preserved original File/MasterMob IDs, native source clocks and full source hashes; fresh standard composition.",fill="white")
    d.text((32,560),"Standard pyaaf2 fresh CFB reserialization and independent source graph traversal; no private project metadata.",fill="white")
    d.text((32,596),f"Explicit refusals: {len(negative)}. Prior output and competing directory preserved. Display thumbnails only.",fill=(175,204,233))
    panel.save(out/"native-edited-aaf-return.png")
    print(json.dumps({"proof_sha256":file_sha(out/"proof.json"),"panel_sha256":file_sha(out/"native-edited-aaf-return.png"),"frames":len(current),"rgba_f32_words_each_pass":metrics["returned_full_rgba_f32_words_each_pass"],"mix_words":mix["words"],"typed_refusals":len(negative)}),flush=True)

if __name__=="__main__":main()

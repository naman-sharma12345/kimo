#!/usr/bin/env python3
"""Author real ASWF OpenEXR optical parts; independently parse original
packed bytes, actual standard multipart native headers/identity, optical
visibility and artist material groups through direct shared-file intake.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile

import numpy as np
import OpenEXR as exr
from chromatic_id_partitions_reference import (ROOT,FIRST,W,H,LAYERS,LABELS,SELECTIONS,
    author as original_author, generate as original_generate, request as group_request, manifest as part_manifest, TUPLES)
from chromatic_contributions_reference import request as shot, pixel, read_rgb, read_beauty, TOOL as PLATE_TOOL
from chromatic_id_partitions_reference import TOOL as GROUP_TOOL
from chromatic_light_group_shot_reference import decimal_optical
from chromatic_depth_bands_reference import round_native
from deep_reference import packed_deep_parts
from deep_object_sequence_reference import sha,replay
from deep_delivery_reference import dtype

TOOL="assemble_verified_chromatic_deep_multipart_sequence"
MODEL="reviewed_chromatic_native_multipart_turnover_v1"
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/chromatic_multipart_shot"
FACILITY_ORDER=("Veil","Core","Flare")


def mixed(source,output,name,mode):
    """Independently author original mixed deep codecs and storage; no Kimo
    packing occurs during fixture authoring. The input native sample words are
    preserved by the SDK, unlike the actual later packed-block copy proof."""
    with exr.File(str(source),separate_channels=True) as f:
        h=f.header();c=f.channels()
        if name=="Veil":c={n:v for n,v in c.items() if n not in "RGB"}
        if mode=="tile":
            t=exr.TileDescription();t.xSize,t.ySize=(5,3) if int(h["dataWindow"][1][0]-h["dataWindow"][0][0]+1)<=16 else (64,32);t.mode=exr.ONE_LEVEL
            h.update(type=exr.deeptile,compression=exr.ZIPS_COMPRESSION,tiles=t)
        else:
            h.pop("tiles",None);h.update(type=exr.deepscanline,compression=exr.NO_COMPRESSION if mode=="none" else exr.ZIPS_COMPRESSION)
        exr.File(h,c).write(str(output))


def author_facility(folder):
    # Genuine external SDK multipart authoring in a deliberately different
    # standard file-order part sequence. Retain the SDK handles while
    # writing; its channel/header objects reference native source buffers.
    for i in range(2):
        handles=[];parts=[]
        for n in FACILITY_ORDER:
            f=exr.File(str(folder/f"{n}-{i}.exr"),separate_channels=True);handles.append(f)
            hdr=dict(f.header());hdr.pop("name",None)
            if n=="Veil":hdr["compression"]=exr.RLE_COMPRESSION
            ch={k:exr.Channel(k,v.pixels.copy(),1,1,v.pLinear) for k,v in f.channels().items()}
            parts.append(exr.Part(hdr,ch,n))
        target=folder/f"facility-{i}.exr";exr.File(parts).write(str(target))
        flags,heads,_,_=packed_deep_parts(target)
        assert flags&0x1800==0x1800
        assert [h[b"name"][1].decode() for h in heads]==list(FACILITY_ORDER)
        assert all(b"chromaticities" in h and b"idManifest" in h for h in heads)
        assert [h[b"compression"][1] for h in heads]==[b"\x01",b"\x00",b"\x02"]


def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory() as t:
        raw=Path(t);original_generate(raw)
        for i in range(2):
            for n in LAYERS:
                mixed(raw/f"{n}-{i}.exr",folder/f"{n}-{i}.exr",n,{"Core":"none","Flare":"tile","Veil":"zips"}[n])
            # Backing is not part of the multipart shot.
            (folder/f"back-{i}.exr").write_bytes((raw/f"back-{i}.exr").read_bytes())
    author_facility(folder)


def request(source,out,w=W,h=H):
    return shot(source,[None]*len(source),out,w,h)


def direct_args(source,backs,out,w=W,h=H,grouped=False,parts=LAYERS):
    # Existing source rows become explicitly named disjoint parts of the
    # same reviewed physical multipart file path for each frame.
    rows=[{n:p for n in parts} for p in source]
    q=group_request(rows,backs,out,w,h) if grouped else shot(rows,backs,out,w,h)
    for f in q["frames"]:
        for s in f["sources"]:
            n=s["plate"];s.update(source_part_index=parts.index(n),source_part_name=n)
    return q


def read_part(path,index,layer):
    with exr.File(str(path),separate_channels=True) as f:
        part=f.parts[index];hdr=part.header;ch=part.channels
        native={n:v.pixels.copy() for n,v in ch.items()}
        spec={n:(v.type(),v.pLinear,v.xSampling,v.ySampling) for n,v in ch.items()}
        manifest=hdr["idManifest"][0]
        fields=list(manifest.getComponents())
        names={e.id():tuple(e.text()) for e in manifest}
        counts=hashlib.sha256();hashes={n:hashlib.sha256() for n in ch}
        total=0;records=[];groups=[]
        selection={t:g for g,matches in SELECTIONS.items() for p,t in matches if p==layer}
        for i,a in enumerate(native["A"].flat):
            n=0 if a is None else len(a);counts.update(struct.pack("<I",n));total+=n
            raw=[];grouped=[]
            if n:
                sample={k:v.flat[i] for k,v in native.items()}
                for name,h in hashes.items():h.update(np.asarray(sample[name],dtype=dtype(spec[name][0])).tobytes())
                for j in range(n):
                    id_=int(sample["objectid0"][j])|(int(sample["objectid1"][j])<<32)
                    assert id_ in names
                    rgb=tuple(float(sample[k][j]) for k in "RGB") if "R" in sample else (0.,)*3
                    assert layer!="Veil" or not any(rgb)
                    values=(*(float(sample[k][j]) for k in ("Z","ZBack","AR","AG","AB","A")),*rgb)
                    raw.append((layer,*values));grouped.append((selection.get(names[id_],"other"),*values))
            records.append(raw);groups.append(grouped)
        audit=dict(samples=total,sample_count_u32le_sha256=counts.hexdigest(),native_planes_sha256={n:h.hexdigest() for n,h in hashes.items()})
    return spec,native,fields,names,audit,records,groups


def packed_digest(blocks):
    counts=hashlib.sha256();samples=hashlib.sha256();n=0
    for coord,cn,pn,rn,payload in blocks:
        assert len(payload)==cn+pn
        for h,word in ((counts,payload[:cn]),(samples,payload[cn:])):
            h.update(struct.pack("<Q",len(word)));h.update(word)
        n+=len(payload)
    return dict(chunks=len(blocks),packed_payload_bytes=n,
        packed_count_blocks_length_prefixed_sha256=counts.hexdigest(),packed_sample_blocks_length_prefixed_sha256=samples.hexdigest())


def check(receipt,dest,source,source_is_packed=False,source_order=LAYERS):
    m=json.loads((dest/"manifest.json").read_text());p=json.loads((dest/"provenance.json").read_text())
    assert m==receipt["package"]["manifest"] and p==receipt["proof"] and p["model"]==MODEL
    assert [x["name"] for x in m["parts"]]==list(LAYERS)
    for k in ("manifest","provenance"):assert sha(dest/(k+".json"))==receipt["package"][k+"_sha256"]
    metrics=dict(original_samples=0,native_words_exact=0,packed_payload_bytes_exact=0,chunks_exact=0,parts_exact=0,unique_source_snapshots=[])
    files=[]
    for i,(src,row,report) in enumerate(zip(source,m["frames"],p["frames"],strict=True)):
        path=dest/row["file"];files.append(path)
        assert row["sha256"]==sha(path) and row["bytes"]==path.stat().st_size
        flags,heads,offsets,parts=packed_deep_parts(path)
        assert flags&0x1800==0x1800 and len(heads)==len(LAYERS)
        assert all(a<b for a,b in zip(offsets,offsets[1:]))
        with exr.File(str(path),separate_channels=True) as f:assert len(f.parts)==len(LAYERS)
        assert report["unique_reviewed_file_snapshots"]==(1 if source_is_packed else len(LAYERS))
        metrics["unique_source_snapshots"].append(report["unique_reviewed_file_snapshots"])
        for j,(n,part_proof) in enumerate(zip(LAYERS,report["parts"],strict=True)):
            op=src if source_is_packed else src[n]
            ix=source_order.index(n) if source_is_packed else 0
            _,_,_,source_parts=packed_deep_parts(op)
            sh,sc=source_parts[ix];dh,dc=parts[j]
            assert sc==dc,(n,"actual original compressed count/sample blocks changed")
            assert dh[b"name"][1].decode()==n and dh[b"lineOrder"][1]==b"\0"
            assert {k:v for k,v in dh.items() if k not in (b"name",b"lineOrder")}=={k:v for k,v in sh.items() if k not in (b"name",b"lineOrder")},(n,set(dh)^set(sh))
            orig=read_part(op,ix,n);got=read_part(path,j,n)
            spec,old,of,ids,audit,_,_=orig;gs,new,gf,gids,gaudit,_,_=got
            assert gs==spec and of==gf and ids==gids and audit==gaudit
            assert audit==part_proof["original_native"]==part_proof["reopened_native"]
            assert part_proof["source"]["sha256"]==sha(op) and part_proof["output_part_index"]==j
            assert hashlib.sha256(sh[b"idManifest"][1]).hexdigest()==part_proof["original_compressed_id_manifest_sha256"]
            packed=packed_digest(sc)
            assert packed==part_proof["copied_original_packed"]==part_proof["reopened_packed"]
            for channel,typ in spec.items():
                for a,b in zip(old[channel].flat,new[channel].flat,strict=True):
                    if a is None:assert b is None;continue
                    assert len(a)==len(b) and np.asarray(a,dtype=dtype(typ[0])).tobytes()==np.asarray(b,dtype=dtype(typ[0])).tobytes()
                    metrics["native_words_exact"]+=len(a)
            metrics["original_samples"]+=audit["samples"]
            metrics["packed_payload_bytes_exact"]+=packed["packed_payload_bytes"]
            metrics["chunks_exact"]+=packed["chunks"]
            metrics["parts_exact"]+=1
    assert metrics["original_samples"]==p["aggregate_original_samples"]
    return metrics,files


def optical_proof(response,dest,source,backs,w,h,grouped=False,source_order=LAYERS):
    """Read actual SDK multipart parts (not an untrusted reconstructed
    single-part substitute), then integrate original cells independently."""
    from decimal import Decimal,localcontext
    from fractions import Fraction
    m=response["package"]["manifest"];p=response["proof"];metrics=dict(rgba_words=0,rgba_bit_exact=0,transmission_words=0,transmission_bit_exact=0,
        max_picture_ulps=0,max_transmission_ulps=0,named_group_words=0,named_group_exact=0,max_group_ulps=0)
    pictures=[]
    for i,(path,bg,row) in enumerate(zip(source,backs,m["frames"],strict=True)):
        inputs=[read_part(path,source_order.index(n),n) for n in LAYERS]
        by_pixel=[a+b+c for a,b,c in zip(*(v[-2] for v in inputs),strict=True)]
        brgb=read_rgb(bg)[0].reshape(-1,3)
        want=np.array([decimal_optical(s,b,rounder=round_native) for s,b in zip(by_pixel,brgb,strict=True)],np.float32).reshape(h,w,4)
        got=read_beauty(dest/"beauty"/row["file"]);pictures.append(got)
        delta=np.abs(want.view(np.uint32).astype(np.int64)-got.view(np.uint32).astype(np.int64));delta[want==got]=0
        assert int(delta.max())<=2,(int(delta.max()),want.flat[delta.argmax()],got.flat[delta.argmax()])
        metrics["rgba_words"]+=got.size;metrics["rgba_bit_exact"]+=int(np.count_nonzero(want.view(np.uint32)==got.view(np.uint32)));metrics["max_picture_ulps"]=max(metrics["max_picture_ulps"],int(delta.max()))
        with localcontext() as ctx:
            ctx.prec=200;trans=[]
            for rays in by_pixel:
                v=[]
                for c in range(4):
                    t=Decimal(1)
                    for rec_ in rays:t*=Decimal(1)-Decimal(rec_[3+c])
                    v.append(np.float32(t) if t in (0,1) else round_native(Fraction(t)))
                trans.append(v)
        exact_t=np.array(trans,np.float32).reshape(h,w,4)
        out=dest/row["file"]
        with exr.File(str(out),separate_channels=True) as f:
            channels={n:v.pixels.copy() for n,v in f.channels().items()}
        actual_t=np.stack([channels["ray.T"+c] for c in "RGBA"],axis=2)
        distance=np.abs(actual_t.view(np.uint32).astype(np.int64)-exact_t.view(np.uint32).astype(np.int64))
        assert int(distance.max())<=1
        metrics["transmission_words"]+=exact_t.size;metrics["transmission_bit_exact"]+=int(np.count_nonzero(distance==0));metrics["max_transmission_ulps"]=max(metrics["max_transmission_ulps"],int(distance.max()))
        if grouped:
            selected=[a+b+c for a,b,c in zip(*(v[-1] for v in inputs),strict=True)]
            want_group=[pixel(x,b,labels=LABELS) for x,b in zip(selected,brgb,strict=True)]
            for n,v in channels.items():
                exp=np.array([z[n] for z in want_group],np.float32).reshape(h,w)
                delta=np.abs(v.view(np.uint32).astype(np.int64)-exp.view(np.uint32).astype(np.int64));delta[v==exp]=0
                assert int(delta.max())<=2,(n,int(delta.max()),v.flat[delta.argmax()],exp.flat[delta.argmax()])
                metrics["max_group_ulps"]=max(metrics["max_group_ulps"],int(delta.max()))
                metrics["named_group_words"]+=v.size;metrics["named_group_exact"]+=int(np.count_nonzero(v.view(np.uint32)==exp.view(np.uint32)))
        assert p["frames"][i]["unique_reviewed_deep_file_snapshots"]==1
        assert p["frames"][i]["shared_multipart_file_snapshots"]==1
    return metrics,pictures


def compare_native(separate,packed,a,b):
    am=a["package"]["manifest"];bm=b["package"]["manifest"]
    assert [r["sha256"] for r in am["frames"]]==[r["sha256"] for r in bm["frames"]]
    for fa,fb in zip(am["frames"],bm["frames"],strict=True):
        assert (separate/fa["file"]).read_bytes()==(packed/fb["file"]).read_bytes()
        assert (separate/"beauty"/fa["file"]).read_bytes()==(packed/"beauty"/fb["file"]).read_bytes()


def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    src=[{n:FIX/f"{n}-{i}.exr" for n in LAYERS} for i in range(2)];backs=[FIX/f"back-{i}.exr" for i in range(2)]
    original={f:sha(f) for row in src for f in row.values()}|{p:sha(p) for p in backs}
    dest=out/"packed";q=request(src,dest);r=call(TOOL,**q);packed_metrics,files=check(r,dest,src)
    # Standard true multipart originals can themselves be turned over
    # again by distinct explicitly named original part identities without
    # changing the actual packed bytes or duplicating physical snapshots.
    repack=out/"repacked";rr=call(TOOL,**direct_args(files,[None]*len(files),repack))
    remetrics,refiles=check(rr,repack,files,True)
    assert [sha(p) for p in files]==[sha(p) for p in refiles]
    separate=out/"separate";a=call(PLATE_TOOL,**shot(src,backs,separate))
    direct=out/"direct";b=call(PLATE_TOOL,**direct_args(files,backs,direct))
    compare_native(separate,direct,a,b);direct_metrics,_=optical_proof(b,direct,files,backs,W,H)
    separate_group=out/"separate-group";c=call(GROUP_TOOL,**group_request(src,backs,separate_group))
    direct_group=out/"direct-group";d=call(GROUP_TOOL,**direct_args(files,backs,direct_group,grouped=True))
    compare_native(separate_group,direct_group,c,d);group_metrics,_=optical_proof(d,direct_group,files,backs,W,H,True)
    facility=[FIX/f"facility-{i}.exr" for i in range(2)]
    from_facility=out/"sdk-facility-reordered"
    fr=call(TOOL,**direct_args(facility,[None]*len(facility),from_facility,parts=FACILITY_ORDER))
    facility_metrics,_=check(fr,from_facility,facility,True,FACILITY_ORDER)
    external=out/"external-sdk-direct"
    er=call(GROUP_TOOL,**direct_args(facility,backs,external,grouped=True,parts=FACILITY_ORDER))
    compare_native(separate_group,external,c,er)
    external_metrics,_=optical_proof(er,external,facility,backs,W,H,True,FACILITY_ORDER)
    baseline=json.loads((FIX/"w35-native-baseline.json").read_text())
    assert all(sha(FIX/n)==h for n,h in baseline["originals"].items())
    for title,receipt,folder in [("plates",a,separate),("groups",c,separate_group)]:
        assert [r["sha256"] for r in receipt["package"]["manifest"]["frames"]]==baseline[title]["utility"]
        beauty=json.loads((folder/"beauty/manifest.json").read_text())
        assert [r["sha256"] for r in beauty["frames"]]==baseline[title]["beauty"]
    preserved={f:sha(f) for f in dest.rglob("*") if f.is_file()};project=call("get_project");history=call("history_list")
    refused=[]
    def refuse(label,tool,q,needle):
        try:call(tool,**q)
        except RuntimeError as e:assert any(n in str(e) for n in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(q["output_dir"])!=dest:assert not Path(q["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
        refused.append(label)
    refuse("no-clobber",TOOL,q,"exists")
    for label,needle,mut in [
        ("duplicate-part","disjoint original part",lambda q:q["frames"][0]["sources"][1].update(source_part_index=q["frames"][0]["sources"][0]["source_part_index"])),
        ("wrong-part-name","part name does not match",lambda q:q["frames"][0]["sources"][1].update(source_part_name="not-reviewed")),
        ("missing-part-name","disjoint original part",lambda q:q["frames"][0]["sources"][0].pop("source_part_name")),
        ("conflicting-source-sha","same reviewed bytes/SHA",lambda q:q["frames"][0]["sources"][0].update(sha256="0"*64)),
        ("conflicting-source-size","same reviewed bytes/SHA",lambda q:q["frames"][0]["sources"][0].update(bytes=q["frames"][0]["sources"][0]["bytes"]+1)),
        ("cross-frame-source","reused across frames",lambda q:[s.update(source_path=str(files[0]),bytes=files[0].stat().st_size,sha256=sha(files[0])) for s in q["frames"][1]["sources"]]),
    ]:
        bad=direct_args(files,backs,out/label);mut(bad);refuse(label,PLATE_TOOL,bad,needle)
    # A shared optional tag inherited by the ordinary parser is NOT enough:
    # W36 requires its physical declaration in each reviewed named part.
    broken=out/"missing-physical-chromaticities.exr";raw=bytearray(files[0].read_bytes())
    start=raw.find(b"chromaticities\0");assert start>0
    raw[start:start+len(b"chromaticities")]=b"chromaticitieX";broken.write_bytes(raw)
    refuse("physically-missing-shared-color",PLATE_TOOL,direct_args([broken,files[1]],backs,out/"missing-color"),
           ("physically declared chromaticities","unsupported semantic metadata"))
    # Newly reviewed hashes do not authorize a structurally invalid packed
    # source, missing original per-part clock or changed stable dictionary.
    for label,n,index,needle in [
        ("truncated-packed-payload","Flare",0,("chunk exceeds file length","offset","truncated")),
        ("invalid-manifest-type","Core",0,"wrong standard IDManifest attribute type"),
        ("missing-exact-clock","Core",0,"must carry exact identity, component association and frame/rate metadata"),
        ("late-changed-dictionary","Core",1,"IDManifest semantics changed"),
        ("holdout-original-emission","Veil",0,"nonzero emission"),
    ]:
        path=out/(label+".exr");src_path=src[index][n]
        if label=="truncated-packed-payload":path.write_bytes(src_path.read_bytes()[:-7])
        elif label=="invalid-manifest-type":
            data=bytearray(src_path.read_bytes());at=data.find(b"idManifest\0idmanifest\0");assert at>=0
            start=at+len(b"idManifest\0");data[start:start+len(b"idmanifest")]=b"idmanifesX";path.write_bytes(data)
        else:
            with exr.File(str(src_path),separate_channels=True) as f:
                hdr=f.header();ch=f.channels()
                if label=="missing-exact-clock":hdr.pop("framesPerSecond")
                elif label=="late-changed-dictionary":
                    fields=list(TUPLES[n]);fields[-1]=("trim","renamed");hdr["idManifest"]=part_manifest(n,labels=fields)
                else:
                    for c in "RGB":
                        v=ch["A"].pixels.copy()
                        for i,a in enumerate(v.flat):
                            if a is not None:v.flat[i]=np.full(len(a),.25,np.float32)
                        ch[c]=exr.Channel(c,v,1,1,False)
                exr.File(hdr,ch).write(str(path))
        bad=[dict(row) for row in src];bad[index][n]=path
        refuse(label,TOOL,request(bad,out/label),needle)
    # Independently SDK-authored shared physical multipart originals with
    # explicit unsupported view or invalid standard deep-state metadata.
    # All three reviewed routes must fail closed, including direct intake.
    for attr,value,needles in [
        ("multiView",["left","right"],("single-view metadata","ambiguous multi-view metadata","multiview deep EXR not supported")),
        ("deepImageState","invalid",("unsupported original multipart deepImageState",)),
    ]:
        bad_path=out/(attr+".exr")
        with exr.File(str(facility[0]),separate_channels=True) as f:
            bad_parts=[]
            for part in f.parts:
                hdr=dict(part.header);name=hdr.pop("name");hdr[attr]=value
                channels={k:exr.Channel(k,v.pixels.copy(),1,1,v.pLinear) for k,v in part.channels.items()}
                bad_parts.append(exr.Part(hdr,channels,name))
            exr.File(bad_parts).write(str(bad_path))
        _,heads,_,_=packed_deep_parts(bad_path);assert all(attr.encode() in h for h in heads)
        invalid=[bad_path,facility[1]];bad_hash=sha(bad_path)
        for tool,suffix,grouped in [(TOOL,"pack",False),(PLATE_TOOL,"direct",False),(GROUP_TOOL,"groups",True)]:
            label=attr+"-"+suffix
            args=direct_args(invalid,[None]*len(invalid) if tool==TOOL else backs,out/label,grouped=grouped,parts=FACILITY_ORDER)
            refuse(label,tool,args,needles)
        assert sha(bad_path)==bad_hash
    assert all(sha(f)==h for f,h in (preserved|original).items())
    result=dict(sdk=exr.__version__,packed=packed_metrics,already_multipart_repack=remetrics,external_sdk_multipart_reorder=facility_metrics,external_sdk_direct_optical=external_metrics,direct_optical=direct_metrics,direct_material_groups=group_metrics,
                native_separate_and_multipart_outputs_byte_identical=True,accepted_w35_single_source_baseline_byte_identical=True,refusals=refused)
    (out/"evidence.json").write_text(json.dumps(result,indent=2))
    return result

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=180) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

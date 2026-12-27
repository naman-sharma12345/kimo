#!/usr/bin/env python3
"""Independently verify native standard manifest copy/prune against OpenEXR SDK.

Usage: python tools/validation/deep_manifest_copy.py /path/to/kimo-mcp NEW_OUT
Needs OpenEXR>=3.3 and NumPy; no network, no engine build.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys
import zlib

import numpy as np
import OpenEXR as exr
from deep_manifest_reference import group

ROOT=Path(__file__).resolve().parents[2]
FIXTURE=ROOT/"crates/kimo-core/tests/fixtures/deep/id_manifest.exr"
ALL=("objectid0","materialid","particleid0")
PARTIAL=("objectid0","materialid")
BEAUTY=["A","B","G","R","Z"]
PAIRED=BEAUTY+["objectid0","objectid1"]
NO_PARTICLE=PAIRED+["materialid"]


def header_attr(path,name=b"idManifest"):
    b=path.read_bytes();p=8
    while b[p]:
        n=b.index(0,p);key=b[p:n];p=n+1
        n=b.index(0,p);kind=b[p:n];p=n+1
        size=struct.unpack_from("<I",b,p)[0];p+=4
        if key==name:
            assert kind==b"idmanifest"
            return b[p:p+size]
        p+=size
    return None


def fields(path):
    with exr.File(str(path),header_only=True) as f:
        m=f.header().get("idManifest")
        if m is None:return {}
        ans={}
        for i in range(m.size()):
            g=m[i];n=sorted(g.getChannels())
            ans[n[0]]={"channels":n,"encoding":g.getEncodingScheme(),"hash":g.getHashScheme(),
                       "components":g.getComponents(),"lifetime":int(g.getLifetime()),
                       "items":[(entry.id(),entry.text()) for entry in g]}
        return ans


def wire_pieces(raw):
    """Locate validated dictionary prefix and each source record with stdlib.

    The official reader verifies semantic contents separately. This small
    independent boundary walker checks literal preservation as well.
    """
    data=zlib.decompress(raw[8:]);assert len(data)==struct.unpack_from("<Q",raw)[0]
    p=0
    def word():
        nonlocal p
        v=struct.unpack_from("<I",data,p)[0];p+=4;return v
    def var():
        nonlocal p
        v=0;shift=0
        while True:
            b=data[p];p+=1;v|=(b&127)<<shift
            if b<128:return v
            shift+=7
    def blob_list():
        nonlocal p
        n=word();lengths=[var() for _ in range(n)]
        v=[]
        for length in lengths:v.append(data[p:p+length]);p+=length
        return v
    assert word()==0
    blob_list()
    count=word();p+=count*8
    prefix=data[:p];count=word();groups={}
    for _ in range(count):
        start=p;channels=blob_list();components=blob_list();p+=1
        for _ in range(2):
            length=word();p+=length
        storage=data[p];p+=1;entries=word()
        for _ in range(entries):
            if storage==0:p+=8
            elif storage==1:p+=4
            else:assert storage==2;var()
            for _ in components:var()
        groups[channels[0].decode()]=data[start:p]
    assert p==len(data)
    return prefix,groups


def verify_pixels(src,dst,channels,window):
    with exr.File(str(src),separate_channels=True) as a, exr.File(str(dst),separate_channels=True) as b:
        aa,bb=a.channels(),b.channels()
        assert set(bb)==set(channels)
        assert tuple(tuple(int(x) for x in y) for y in b.header()["dataWindow"])==((window[0],window[1]),(window[2],window[3]))
        assert all(np.array_equal(x,y) for x,y in zip(a.header()["displayWindow"],b.header()["displayWindow"]))
        for n in channels:
            u,v=aa[n],bb[n]
            assert u.type()==v.type() and u.pLinear==v.pLinear
            for y in range(window[1],window[3]+1):
                for x in range(window[0],window[2]+1):
                    original=u.pixels[y,x] if 0<=x<=2 and y==0 else None
                    changed=v.pixels[y-window[1],x-window[0]]
                    if original is None:assert changed is None
                    else:assert changed.dtype==original.dtype and changed.shape==original.shape and changed.tobytes()==original.tobytes()


def invalid_group_files(src,out):
    # Author wrong group bindings with the official SDK to ensure validation
    # cannot be bypassed by otherwise legitimate container serialization.
    with exr.File(str(src),separate_channels=True) as f:
        base=dict(f.header())
        original=base["idManifest"]
        channels={n:exr.Channel(n,c.pixels,1,1,c.pLinear) for n,c in f.channels().items()}
        for name,names,encoding,ident in [
            ("duplicate_group",["objectid0"],"id",1),
            ("missing_native_channel",["ghost"],"id",1),
            ("unknown_encoding",["particleid0","particleid1"],"alien",1),
            ("wide_single_word",["materialid"],"id",0x100000000),
            ("wrong_channel_type",["Z"],"id",1),
        ]:
            manifest=exr.IDManifest()
            manifest.add(original[0])
            manifest.add(group(names,["sample_name"],encoding,[(ident,["untrusted"])],exr.LIFETIME_SHOT))
            base["idManifest"]=manifest
            path=out/(name+".exr")
            exr.File(base,channels).write(str(path))
            yield path


def run(call,out,src=FIXTURE):
    out.mkdir(exist_ok=False,parents=True)
    original=src.read_bytes()
    old_attr=header_attr(src)
    original_fields=fields(src)
    old_prefix,old_groups=wire_pieces(old_attr)
    assert sum(len(g["items"]) for g in original_fields.values())==145
    with exr.File(str(src),header_only=True) as f:
        all_channels=sorted(c.name for c in f.header()["channels"])
    calls=[]
    for name,policy,channels,window,tile,want in [
        ("preserve_scan","preserve",all_channels,[0,0,2,0],None,ALL),
        ("preserve_tiled_crop","preserve",all_channels,[1,0,2,0],[2,1],ALL),
        ("preserve_tiled_pad","preserve",all_channels,[-1,0,3,1],[3,2],ALL),
        ("preserve_without_beauty","preserve",["objectid0","objectid1","materialid","particleid0","particleid1"],[0,0,2,0],None,ALL),
        ("prune_all_kept","prune",all_channels,[0,0,2,0],None,ALL),
        ("prune_particle","prune",NO_PARTICLE,[1,0,2,0],[2,1],PARTIAL),
        ("prune_to_material","prune",BEAUTY+["materialid"],[0,0,2,0],None,("materialid",)),
        ("prune_to_object","prune",PAIRED,[0,0,2,0],None,("objectid0",)),
        ("prune_to_particle","prune",BEAUTY+["particleid0","particleid1"],[0,0,2,0],None,("particleid0",)),
        ("prune_none","prune",BEAUTY,[0,0,2,0],None,()),
        ("default_drop",None,all_channels,[0,0,2,0],None,()),
    ]:
        dst=out/(name+".exr")
        q=dict(source_path=str(src),path=str(dst),channels=channels,data_window=window,compression="zips")
        if policy:q["id_manifest_policy"]=policy
        if tile:q["tile_size"]=tile
        r=call("extract_deep_channels",**q);calls.append(dict(args=q,result=r))
        verify_pixels(src,dst,channels,window)
        actual=fields(dst);assert list(actual)==list(want)
        assert actual=={k:original_fields[k] for k in want}
        attr=header_attr(dst)
        if want==ALL:assert attr==old_attr and r["id_manifest"]["original_attribute_bytes_preserved"]
        elif want:
            prefix,groups=wire_pieces(attr)
            assert prefix==old_prefix and groups=={k:old_groups[k] for k in want}
            assert r["id_manifest"]["original_dictionary_kept_in_output"]
            assert not r["id_manifest"]["privacy_sanitization"]
        else:assert attr is None
    prior=out/"previous.exr";original_prior=b"your previous master";prior.write_bytes(original_prior)
    negatives=[]
    base=dict(source_path=str(src),path=str(prior),id_manifest_policy="prune")
    for policy,chs in [("preserve",PAIRED),("preserve",BEAUTY),("prune",BEAUTY+["objectid0"]),
                       ("prune",PAIRED+["particleid1"]),("prune",BEAUTY+["particleid0"])]:
        negatives.append(dict(base,id_manifest_policy=policy,channels=chs))
    negatives += [dict(base,metadata_keys=["idManifest"]),
                  dict(base,id_manifest_policy="drop",metadata_keys=["idManifest"]),
                  dict(base,source_path=str(src.parent/"id_64_pair.exr"))]
    for path in invalid_group_files(src,out):
        negatives.append(dict(base,source_path=str(path),channels=PAIRED))
    raw=src.read_bytes();start=raw.index(b"idManifest\0idmanifest\0")+len(b"idManifest\0idmanifest\0")+4
    for name,modified in [
        ("bad_declared_length",raw[:start]+struct.pack("<Q",2**64-1)+raw[start+8:]),
        ("bad_zlib_checksum",raw[:start+len(old_attr)-1]+bytes([raw[start+len(old_attr)-1]^0x55])+raw[start+len(old_attr):]),
    ]:
        path=out/(name+".exr");path.write_bytes(modified)
        negatives.append(dict(base,source_path=str(path)))
    for q in negatives:
        try:call("extract_deep_channels",**q)
        except RuntimeError as e:calls.append(dict(args=q,error=str(e)))
        else:raise AssertionError(("unexpected acceptance",q))
        assert prior.read_bytes()==original_prior
    assert src.read_bytes()==original
    rec=dict(sdk=exr.__version__,original_attr_bytes=len(old_attr),
             source_named_entries=145,source_group_records=len(old_groups),
             successful_native_operations=11,expected_refusals=len(negatives),
             source_sha256=hashlib.sha256(original).hexdigest(),
             exact_native_words_and_kept_wire_groups=True)
    (out/"calls.json").write_text(json.dumps(calls,indent=2))
    (out/"evidence.json").write_text(json.dumps(rec,indent=2))
    return rec


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("kimo_mcp",type=Path);p.add_argument("out",type=Path)
    a=p.parse_args();sys.path.insert(0,str(ROOT/"examples"))
    from mcp_client import Kimo
    with Kimo(exe=str(a.kimo_mcp.resolve()),timeout=120) as k:
        print(json.dumps(run(k.call,a.out.resolve()),indent=2))

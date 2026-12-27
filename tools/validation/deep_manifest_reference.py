"""Author and inspect the deep ID manifest acceptance plate with ASWF OpenEXR.

Usage: python deep_manifest_reference.py PATH --generate FROM_DEEP_PAIR
       python deep_manifest_reference.py PATH [--verify-json native-pages.json]
External SDK/NumPy are not needed by the native engine.
"""
import argparse
import json
from pathlib import Path

import numpy as np
import OpenEXR as exr


def group(channels, components, encoding, entries, lifetime):
    g = exr.ChannelGroupManifest()
    g.setChannels(set(channels))
    g.setComponents(components)
    g.setEncodingScheme(encoding)
    g.setHashScheme("none")
    g.setLifetime(lifetime)
    for ident, labels in entries:
        g.insert(ident, labels)
    return g


def generate(path, source):
    # 145 SDK manifest entries. Some names are intentionally not present
    # in this shot's pixels; manifest lookup must not claim sample coverage.
    asset = [(i, ["asset/" + "a"*256 + "/leaf/%03d" % i,
                   "café" if i % 2 == 0 else "cafè"]) for i in range(138)]
    asset += [(0x80000001fffffffe, ["edge", "blue"]),
              (0x80000001ffffffff, ["hero", "red"]),
              (0x80000002ffffffff, ["prop", "green"])]
    manifest = exr.IDManifest()
    manifest.add(group(["objectid0","objectid1"], ["asset","material"], "id2",
                       asset, exr.LIFETIME_SHOT))
    manifest.add(group(["materialid"], ["material"], "id",
                       [(0x70000000, ["cloth"]), (0xf0000000, ["wood"])], exr.LIFETIME_FRAME))
    manifest.add(group(["particleid0","particleid1"], ["particle"], "id2",
                       [(0x4000000000000000, ["first"]), (0xf000000000000000, ["last"])],
                       exr.LIFETIME_STABLE))
    with exr.File(str(source), separate_channels=True) as f:
        channels = {}
        for name, channel in f.channels().items():
            new = {"id.low":"objectid0", "id.high":"objectid1"}.get(name, name)
            channels[new] = exr.Channel(new,channel.pixels,1,1,channel.pLinear)
        for name, word in [("materialid",0x70000000),("particleid0",0),("particleid1",0x40000000)]:
            a = np.empty((1,3),dtype=object)
            for x, row in enumerate(f.channels()["A"].pixels[0]):
                a[0,x] = None if row is None else np.full(len(row),word,dtype=np.uint32)
            channels[name] = exr.Channel(name,a,1,1,True)
        header=dict(f.header());header["idManifest"]=manifest
        exr.File(header,channels).write(str(path))


def expected(path):
    with exr.File(str(path),header_only=True) as f:
        manifest = f.header()["idManifest"]
        output={}
        for i in range(manifest.size()):
            g=manifest[i]; names=sorted(g.getChannels())
            digits=16 if g.getEncodingScheme()=="id2" else 8
            output[names[0]]=[{"id":f"0x{e.id():0{digits}x}",
                               "components":dict(zip(g.getComponents(),e.text(),strict=True))}
                              for e in g]
        assert sum(map(len,output.values()))==145
        return output

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("source",type=Path)
    p.add_argument("--generate",type=Path,metavar="FROM_DEEP_PAIR")
    p.add_argument("--verify-json",type=Path,metavar="NATIVE_PAGES")
    args=p.parse_args()
    if args.generate: generate(args.source,args.generate)
    rows=expected(args.source)
    if args.verify_json: assert json.loads(args.verify_json.read_text())==rows
    print("Official SDK read all 145 ID manifest records", "and matched native pages" if args.verify_json else "")

#!/usr/bin/env python3
"""Official OpenEXR SDK fixture -> actual Kimo Cryptomatte selection -> SDK readback.

Usage: PYTHONPATH=<OpenEXR SDK + numpy> python3 flat_exr_cryptomatte_proof.py <kimo-mcp> <out>
Independently computes standard Murmur3 bit IDs and absolute ranked coverage;
visualization is actual Kimo float output, no synthetic output replacement.
"""
import argparse, hashlib, json, os, sys
from pathlib import Path
import numpy as np
import OpenEXR

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo

# MurmurHash3 x86-32, seed 0, independent Python words/tail and exponent
# normalization from https://github.com/Psyop/Cryptomatte/tree/master/specification.
def murmur(name):
    data=name.encode("utf-8")
    mask=(1<<32)-1
    h=0
    def rot(v,n):return ((v<<n)|(v>>(32-n)))&mask
    def mix(k):return rot(k*0xcc9e2d51&mask,15)*0x1b873593&mask
    end=len(data)//4*4
    for pos in range(0,end,4):
        h^=mix(int.from_bytes(data[pos:pos+4],"little"))
        h=(rot(h,13)*5+0xe6546b64)&mask
    if end<len(data):h^=mix(int.from_bytes(data[end:],"little"))
    h^=len(data);h^=h>>16;h=h*0x85ebca6b&mask;h^=h>>13;h=h*0xc2b2ae35&mask;h^=h>>16
    return h
def crypto_bits(name):
    h=murmur(name)
    return h^(1<<23) if (h>>23)&255 in (0,255) else h

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path);parser.add_argument("out",type=Path)
    args=parser.parse_args();out=args.out.resolve();out.mkdir(parents=True,exist_ok=True)
    files=["beauty-source.exr","ranked-source.exr","selected-coverage.exr","selected-beauty.exr","selected.kimo.json","proof.json"]
    for n in files:
        if (out/n).exists():raise FileExistsError(out/n)
    h,w=36,64;x=np.broadcast_to(np.arange(w),(h,w))
    names=["ship,hero","edge_298","glass"];bits={n:crypto_bits(n) for n in names}
    assert bits=={"ship,hero":0x81ef6241,"edge_298":0x80d0c467,"glass":0xc17feb92}
    assert murmur("edge_298")==0x8050c467
    prefix="CryptoObject";key=f"{crypto_bits(prefix):08x}"[:7]
    md={f"cryptomatte/{key}/name":prefix,f"cryptomatte/{key}/hash":"MurmurHash3_32",
        f"cryptomatte/{key}/conversion":"uint32_to_float32",
        f"cryptomatte/{key}/manifest":json.dumps({n:f"{b:08x}" for n,b in bits.items()})}
    a=np.where(x<32,.5,np.where(x<48,1.,0.)).astype(np.float32)
    straight=np.stack([np.where(x<16,4.,0.),np.where((x>=32)&(x<48),2.,0.),np.where((x>=16)&(x<32),4.,0.)],axis=-1).astype(np.float32)
    head={"compression":OpenEXR.ZIP_COMPRESSION,"type":OpenEXR.scanlineimage}
    beauty={n:(straight[:,:,i]*a).copy() for i,n in enumerate("RGB")};beauty["A"]=a.copy()
    OpenEXR.File(head,beauty).write(str(out/"beauty-source.exr"))
    def fbits(ids):return np.asarray(ids,dtype=np.uint32).view(np.float32)
    def cov(v):return np.asarray(v,dtype=np.float32)
    rank0_id=fbits(np.where(x<16,bits[names[0]],np.where(x<32,bits["glass"],np.where(x<48,bits[names[0]],0))))
    rank0_w=cov(np.where(x<16,.25,np.where(x<32,.5,np.where(x<48,.375,0))))
    rank1_id=fbits(np.where((x<16)|((x>=32)&(x<48)),bits["glass"],0))
    rank1_w=cov(np.where(x<16,.125,np.where((x>=32)&(x<48),.5,0)))
    rank2_id=fbits(np.where((x<16)|((x>=32)&(x<48)),bits[names[1]],0))
    rank2_w=cov(np.where((x<16)|((x>=32)&(x<48)),.125,0))
    zero=np.zeros((h,w),np.float32)
    raw={}
    for idx,vals in enumerate([(rank0_id,rank0_w,rank1_id,rank1_w),(rank2_id,rank2_w,zero,zero)]):
        for name,value in zip("RGBA",vals):raw[f"{prefix}{idx:02d}.{name}"]=value
    OpenEXR.File(dict(head,**md),{n:v.copy() for n,v in raw.items()}).write(str(out/"ranked-source.exr"))
    with OpenEXR.File(str(out/"ranked-source.exr"),separate_channels=True) as f:
        for name,value in raw.items():
            assert np.array_equal(f.channels()[name].pixels.view(np.uint32),value.view(np.uint32)),name

    # Independent selected coverage from exact unsigned hash bits and native
    # weights—not an epsilon float comparison or RGB key.
    expected=np.zeros((h,w),np.float64)
    selected={bits[names[0]],bits[names[1]]}
    for ids,weights in [(rank0_id,rank0_w),(rank1_id,rank1_w),(rank2_id,rank2_w)]:
        expected+=np.where(np.isin(ids.view(np.uint32),list(selected)),weights,0)
    assert np.all(expected<=a)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(args.binary.resolve()),timeout=120) as k:
        c=k.call;c("new_project",width=w,height=h,fps=24)
        c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
        asset=c("import_media",path=str(out/"beauty-source.exr"))["asset_id"]
        track=c("add_track")["track_id"]
        clip=c("add_clip",track_id=track,asset_id=asset,source_type="media",start=0,duration=1)["clip_id"]
        reply=c("attach_flat_exr_cryptomatte",clip_id=clip,path=str(out/"ranked-source.exr"),layer=prefix,beauty_alpha="associated")
        assert reply["manifest_names"]==sorted(names)
        for mode,output in [("matte","selected-coverage.exr"),("cutout","selected-beauty.exr")]:
            fx=c("add_effect",clip_id=clip,kind="cryptomatte_select",strings={"selection":json.dumps(names[:2]),"mode":mode})["effect_id"]
            if mode=="cutout":c("save_project",path=str(out/"selected.kimo.json"))
            result=c("render_float_exr",time=.5,path=str(out/output))
            assert not result["output_transform_applied"]
            c("remove_effect",clip_id=clip,effect_id=fx)
    def read(path):
        with OpenEXR.File(str(out/path),separate_channels=True) as f:
            return np.stack([f.channels()[n].pixels for n in "RGBA"],axis=-1)
    matte=read("selected-coverage.exr");cutout=read("selected-beauty.exr")
    assert np.max(np.abs(matte[:,:,:3]-expected[:,:,None]))<3e-5
    # Native delivery is opaque associated RGB. Exact cutout alpha is also
    # covered by the independent internal timeline integration fixture.
    desired=straight*expected[:,:,None]
    assert np.max(np.abs(cutout[:,:,:3]-desired))<3e-5
    assert np.all(matte[:,:,3]==1) and np.all(cutout[:,:,3]==1)
    proof={"sdk_version":OpenEXR.__version__,"binary":args.binary.name,"manifest_bits":{n:f"{b:08x}" for n,b in bits.items()},
           "edge_raw_hash":f"{murmur('edge_298'):08x}","selected":names[:2],"native_rank_bits_verified":True,
           "max_coverage_error":float(np.max(np.abs(matte[:,:,:3]-expected[:,:,None]))),
           "max_associated_beauty_error":float(np.max(np.abs(cutout[:,:,:3]-desired))),
           "pixels_checked":w*h,"delivery_alpha":"opaque; native absolute coverage output independently verified",
           "file_sha256":{n:hashlib.sha256((out/n).read_bytes()).hexdigest() for n in files if n!="proof.json"}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(proof,indent=2))
if __name__=="__main__":main()

"""Independent ASWF OpenEXR SDK proof for Kimo's verified native sequence.

Author FLOAT32 RGBA and HALF RGB frames, including actual CC0 stock-derived
plates; compare full straight F32LE input receipts and associated native
render output to exact independent arrays, not 8-bit preview metrics.

PYTHONPATH=/path/to/OpenEXR-sdk python tools/validation/verified_exr_sequence_sdk.py \
  --engine /path/to/kimo-mcp --stock Mt_Hood_Aerial_View.webm --out /new/dir
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
from mcp_client import Kimo,KimoError

W,H=192,108
FPS=24000/1001
RECORD=7
FIRST=1001
CHROMA=(.64,.33,.30,.60,.15,.06,.3127,.329)

def sha(b):return hashlib.sha256(b).hexdigest()

def file_sha(p):
    h=hashlib.sha256()
    with p.open("rb") as f:
        while block:=f.read(1<<20):h.update(block)
    return h.hexdigest()

def sdk_write(path,n,raw):
    hdr={"type":exr.scanlineimage,"compression":exr.ZIP_COMPRESSION,"chromaticities":CHROMA,
         "whiteLuminance":100.,"colorInteropID":"lin_rec709_scene",
         "kimoPlateFrame":n,"kimoPlateRateNum":24000,"kimoPlateRateDen":1001}
    if raw.shape[-1]==4:hdr["kimoAlphaMode"]="straight"
    chans={k:np.ascontiguousarray(raw[:,:,i]) for i,k in enumerate("RGBA"[:raw.shape[-1]])}
    exr.File(hdr,chans).write(str(path))

def sdk_read(path):
    with exr.File(str(path),separate_channels=True) as im:
        chans=im.channels();keys="RGBA" if "A" in chans else "RGB"
        vals=[chans[k].pixels.astype(np.float32) for k in keys]
        if len(vals)==3:vals.append(np.ones(vals[0].shape,np.float32))
        return np.stack(vals,axis=-1)

def synthetic(i,rgba):
    y,x=np.indices((H,W),dtype=np.int32)
    rgb=np.stack([1.5+(x%13)*.125+i*.25,(y%7)*.125-.375,.125+(x%5+y%5)*.125],axis=-1).astype(np.float32)
    if not rgba:return rgb.astype(np.float16)
    alpha=((x+y+i)%4+1).astype(np.float32)*.25
    return np.dstack((rgb,alpha))

def stock_raw(stock):
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="3835d09b8ed499b1f808c39789da5be9c7990381"
    # Independently decode actual CC0 picture samples and declare the
    # conversion to linear Rec709 for this facility proof. This is an
    # authored plate interpretation, not a calibrated camera IDT.
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(stock),"-an",
        "-vf",f"select='eq(n,29)+eq(n,43)+eq(n,73)+eq(n,91)',scale={W}:{H},format=rgb24",
        "-fps_mode","passthrough","-filter_threads","1","-pix_fmt","rgb24","-f","rawvideo","-"])
    rgb=np.frombuffer(raw,np.uint8).reshape(4,H,W,3).astype(np.float64)/255.
    linear=np.where(rgb<.081,rgb/4.5,((rgb+.099)/1.099)**(1/.45))
    # Creative exposure variation on the independently decoded picture,
    # retained in float storage; not claiming the source was originally HDR.
    linear=(linear*np.array([1.,1.25,1.5,1.75]).reshape(4,1,1,1)).astype(np.float32)
    return [np.dstack((arr,np.ones((H,W),np.float32))) for arr in linear]

def author(folder,frames,rgba):
    folder.mkdir();rows=[];decoded=[]
    for i,raw in enumerate(frames):
        n=FIRST+i;name=f"frame_{n:08}.exr";path=folder/name
        sdk_write(path,n,raw)
        read=sdk_read(path)
        expected=raw.astype(np.float32)
        if not rgba:expected=np.dstack((expected,np.ones((H,W),np.float32)))
        assert np.array_equal(read,expected)
        decoded.append(read)
        rows.append({"frame":n,"file":name,"bytes":path.stat().st_size,"sha256":file_sha(path)})
    manifest={"schema":"kimo.verified-exr-sequence.1","width":W,"height":H,"first_frame":FIRST,
        "rate":{"num":24000,"den":1001},"transfer":"scene_linear","gamut":0,"reference_white_nits":100.,
        "alpha":"straight" if rgba else "opaque","storage":"float32" if rgba else "half","frames":rows}
    raw=json.dumps(manifest,indent=2).encode();(folder/"manifest.json").write_bytes(raw)
    return sha(raw),decoded,manifest

def render_check(k,out,expected):
    k.call("export_scene_linear_exr_sequence",dest_dir=str(out),start_frame=RECORD,frame_count=len(expected),alpha_mode="associated")
    result=[]
    for i,want in enumerate(expected):
        p=out/f"frame_{RECORD+i:08}.exr";actual=sdk_read(p);assoc=want.copy()
        assoc[:,:,:3]*=assoc[:,:,3:]
        np.testing.assert_array_equal(actual,assoc)
        result.append(file_sha(p))
    return result

def prove(engine,folder,frames,rgba,out):
    h,expected,manifest=author(folder,frames,rgba)
    with Kimo(engine) as k:
        k.call("new_project",width=W,height=H,fps=FPS,render_quality="current")
        k.call("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":1})
        tid=k.call("add_track")["track_id"]
        args=dict(directory=str(folder),manifest_sha256=h,track_id=tid,record_start_frame=RECORD)
        before=k.call("get_project")
        planned=k.call("ingest_verified_exr_sequence",**args,dry_run=True)
        assert before==k.call("get_project")
        applied=k.call("ingest_verified_exr_sequence",**args)
        assert planned["frames"]==applied["frames"]
        assert sha(applied["original_manifest_utf8"].encode())==h
        for i,(row,want) in enumerate(zip(applied["frames"],expected)):
            assert row["record_frame"]==RECORD+i and row["source_frame"]==FIRST+i
            assert row["decoded_straight_rgba_f32le_sha256"]==sha(np.asarray(want,dtype="<f4").tobytes())
        path=out/"reopen.kimo";k.call("save_project",path=str(path))
    with Kimo(engine) as k:
        k.call("load_project",path=str(path))
        rendered=render_check(k,out/"rendered",expected)
    for row in manifest["frames"]:assert file_sha(folder/row["file"])==row["sha256"]
    return {"manifest_sha256":h,"frames":applied["frames"],"rendered_sha256":rendered}

def panel(path,rgba_dir,half_dir):
    # Visual summary only; all float comparisons occurred before display.
    p=Image.new("RGB",(W*4,2*(H+28)),(20,23,29));d=ImageDraw.Draw(p)
    for j,(root,indices,tag) in enumerate([(rgba_dir,range(4,8),"real stock"),(half_dir,[0,1,2],"HALF RGB")]):
        for col,i in enumerate(indices):
            f=root/f"frame_{RECORD+i:08}.exr";rgb=sdk_read(f)[:,:,:3];lin=np.maximum(rgb,0)/(1+np.maximum(rgb,0))
            rgb=np.where(lin<=.0031308,lin*12.92,1.055*np.power(lin,1/2.4)-.055)
            x,y=W*col,(H+28)*j;p.paste(Image.fromarray(np.rint(np.clip(rgb,0,1)*255).astype(np.uint8)),(x,y));d.text((x+4,y+H+5),f"{tag} #{i+1}",fill="white")
    p.save(path)

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,type=Path,required=True)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    engine=str(a.engine.resolve())
    rgba=out/"rgba";half=out/"half";rgba.mkdir();half.mkdir()
    proof1=prove(engine,rgba/"originals",[synthetic(i,True) for i in range(4)]+stock_raw(a.stock.resolve()),True,rgba)
    proof2=prove(engine,half/"originals",[synthetic(i,False) for i in range(3)],False,half)
    panel(out/"sdk-native-sequence.png",rgba/"rendered",half/"rendered")
    report={"tested_engine_sha256":file_sha(Path(engine)),"openexr_sdk":exr.__version__,"source_stock":"Mt Hood Aerial View / Pastelitodepapa / CC0",
            "project_rate":"24000/1001","image_dimensions":[W,H],"float32_rgba_frames":8,"half_rgb_frames":3,
            "real_stock_frames":4,"all_straight_f32le_hashes_exact":True,"all_associated_rgba_samples_exact":True,
            "total_complete_rgba_pixels_compared":11*W*H,
            "float32":proof1,"half":proof2,"scope":"native verified flat lossless sequence, no vendor comparison"}
    (out/"proof.json").write_text(json.dumps(report,indent=2))
    print(json.dumps(report,indent=2))

if __name__=="__main__":main()

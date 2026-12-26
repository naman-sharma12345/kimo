"""Native MCP configured-SDR finish regression, tiny deterministic float source.

Usage: python examples/display_finish_proof.py /path/to/new-kimo-mcp output/
 [--baseline /path/to/binary-before-display-finish]
Requires ffmpeg, NumPy, tifffile. Optional PyOpenColorIO 2.5.1 provides an
additional independent FileTransform reference. All source assets constructed
by this test, no network. Run from a fresh output directory.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess

import numpy as np
import tifffile
from mcp_client import Kimo, KimoError

W, H, FPS = 64, 48, 24
DURATION = .5
TS = 7 / FPS
SETTINGS=dict(enabled=True,working_gamut=0,input_gamut=0,input_transfer=0,
              output_gamut=0,output_transfer=1,reference_white=100)


def float_tiff(path):
    # RGB float, uncompressed, independently authored; values intentionally
    # include signed and >1 radiance as well as ordinary display-range values.
    rng=np.random.default_rng(701)
    x=rng.uniform(-.02,1.40,(H,W,3)).astype("<f4")
    x[0,0]=[.03,.18,.5];x[0,1]=[.8,1.1,-.01];x[0,2]=[2.,.5,.02]
    count=10;off=8+2+count*12+4;bits=off;sample=bits+6;pixels=sample+6
    fields=[(256,4,1,W),(257,4,1,H),(258,3,3,bits),(259,3,1,1),
            (262,3,1,2),(273,4,1,pixels),(277,3,1,3),(278,4,1,H),
            (279,4,1,W*H*12),(339,3,3,sample)]
    header=b"II"+struct.pack("<HI",42,8)+struct.pack("<H",count)
    header+=b"".join(struct.pack("<HHII",*f) for f in fields)
    header+=struct.pack("<I",0)+struct.pack("<HHH",32,32,32)+struct.pack("<HHH",3,3,3)
    path.write_bytes(header+x.tobytes())


def write_lut(path):
    rows=["LUT_1D_SIZE 3","LUT_1D_INPUT_RANGE 0 1","LUT_3D_SIZE 2",
          "LUT_3D_INPUT_RANGE 0 1","0 0 0","0.18 0.24 0.36","1 1 1"]
    for b in range(2):
        for g in range(2):
            for r in range(2):rows.append(f"{.08+.74*r+.1*b:.9f} {.02+.8*g:.9f} {.12+.68*b:.9f}")
    path.write_text("\n".join(rows)+"\n",encoding="utf-8")


def srgb(x):
    a=np.abs(x)
    return np.sign(x)*np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)


def oracle(rgb):
    x=np.clip(rgb,0,1)
    k=np.array([.18,.24,.36])
    z=np.where(x<=.5,2*x*k,k+2*(x-.5)*(1-k))
    return np.stack([.08+.74*z[...,0]+.1*z[...,2],.02+.8*z[...,1],.12+.68*z[...,2]],axis=-1)


def read_raw(path,pix):
    return subprocess.check_output(["ffmpeg","-v","error","-i",str(path),
             "-map","0:v:0","-f","rawvideo","-pix_fmt",pix,"-"])


def read16(path):return np.frombuffer(read_raw(path,"rgba64le"),dtype="<u2").reshape(H,W,4)


def reject(k,tool,**args):
    try:k.call(tool,**args)
    except KimoError:return
    raise AssertionError(f"{tool} unexpectedly accepted invalid/unsupported request")


def stills(k,out,label):
    for tool,suffix in (("render_frame","png"),("render_high_bit_still","16.png"),("render_float_tiff","float.tiff")):
        k.call(tool,time=TS,path=str(out/f"{label}.{suffix}"))


def configure(k,source):
    k.call("project_set",width=W,height=H,fps=FPS)
    a=k.call("import_media",path=str(source))["asset_id"]
    tr=k.call("add_track")["track_id"]
    k.call("add_clip",track_id=tr,source_type="media",asset_id=a,start=0,duration=DURATION)
    k.call("set_color_pipeline",settings=SETTINGS)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path);p.add_argument("output",type=Path)
    p.add_argument("--baseline",type=Path)
    a=p.parse_args();o=a.output.resolve();o.mkdir(parents=True,exist_ok=False)
    source=o/"source-float.tiff";lut=o/"show.cube";float_tiff(source);write_lut(lut)
    res={}
    with Kimo(str(a.binary.resolve())) as k:
        configure(k,source)
        stills(k,o,"no-profile")
        k.call("save_project",path=str(o/"no-profile.kimo"))
        assert "display_finish" not in json.loads((o/"no-profile.kimo").read_text())
        k.call("export",path=str(o/"no-profile.mp4"),audio=False,crf=0)
        step={"kind":"lut","path":str(lut)}
        profile=k.call("set_display_finish",steps=[step])["profile"]
        assert profile["steps"][0]["sha256"]==hashlib.sha256(lut.read_bytes()).hexdigest()
        assert k.call("inspect_display_finish")["ready"]
        stills(k,o,"profile")
        work=tifffile.imread(o/"no-profile.float.tiff")
        assert np.array_equal(work,tifffile.imread(o/"profile.float.tiff"))
        assert work[...,0].min()<0 and work[...,0].max()>1
        linear=work[...,:3].astype(np.float64)
        display=srgb(linear);expect=oracle(display)
        actual=read16(o/"profile.16.png")[...,:3].astype(np.float64)/65535
        err=np.abs(actual-expect)*65535
        assert err.max()<=3.0,err.max()
        wrong=srgb(oracle(linear))
        double=srgb(expect)
        assert np.max(np.abs(wrong-actual))>.04
        assert np.max(np.abs(double-actual))>.04
        res.update(working_float_unchanged=True,independent_oracle_max_16bit_codes=float(err.max()),
                   wrong_order_max_abs=float(np.max(np.abs(wrong-actual))),
                   double_transform_max_abs=float(np.max(np.abs(double-actual))))
        try:
            import PyOpenColorIO as ocio
        except ImportError:
            res["external_ocio"]="not installed"
        else:
            f=ocio.FileTransform(src=str(lut),interpolation=ocio.INTERP_TETRAHEDRAL)
            proc=ocio.Config.CreateRaw().getProcessor(f).getDefaultCPUProcessor()
            reference=display.astype(np.float32)
            proc.apply(ocio.PackedImageDesc(reference,W,H,3))
            err=np.abs(reference.astype(float)-actual)*65535
            assert err.max()<=3.0,err.max()
            res["external_ocio_max_16bit_codes"]=float(err.max())
        audit=k.call("audit_display_finish",time=TS)
        res["audit"]=audit
        reject(k,"set_color_pipeline",settings={**SETTINGS,"output_gamut":1,"output_transfer":6})
        reject(k,"set_display_finish",steps=[{"kind":"film_finish","params":{"grain":.9}}])
        assert k.call("inspect_display_finish")["profile"]==profile
        unsupported=o/"unsupported.mov"
        reject(k,"export_alpha",path=str(unsupported),format="prores4444")
        assert not unsupported.exists()

        # A seeded finish is stable across separately rendered absolute chunks.
        k.call("set_display_finish",steps=[step,{"kind":"film_finish","params":
            {"bloom":0.,"halation":0.,"vignette":0.,"grain":.035}}])
        k.call("save_project",path=str(o/"profile.kimo"))
        for name,extra in [("full",{}),("first",{"start":0,"end":.25}),("second",{"start":.25,"end":.5})]:
            k.call("export",path=str(o/(name+".mp4")),audio=False,crf=0,**extra)
        full=read_raw(o/"full.mp4","yuv420p")
        assert len(full)==W*H*3//2*12
        assert full==read_raw(o/"first.mp4","yuv420p")+read_raw(o/"second.mp4","yuv420p")
        k.call("export_high_bit",path=str(o/"master.mkv"),format="ffv1_16")
        raw=read_raw(o/"master.mkv","gbrp16le");assert len(raw)==W*H*3*2*12
        k.call("render_high_bit_still",time=TS,path=str(o/"master-frame.png"))
        words=np.frombuffer(raw,np.dtype("<u2")).reshape(12,3,H,W)
        expected=read16(o/"master-frame.png")[...,:3]
        assert np.array_equal(words[7,[2,0,1]].transpose(1,2,0),expected)
        res.update(absolute_grain_chunk_parity=True,lossless_16bit_frame_parity=True)
        k.call("collect_project",dest_dir=str(o/"collected"),project_name="portable.kimo")
    moved=o/"moved";(o/"collected").rename(moved)
    with Kimo(str(a.binary.resolve())) as k:
        k.call("load_project",path=str(moved/"portable.kimo"))
        deps=k.call("list_dependencies",check_hash=True)["items"]
        assert all(x["status"]=="ok" for x in deps),deps
        k.call("render_high_bit_still",time=TS,path=str(o/"moved.png"))
        assert np.array_equal(read16(o/"moved.png"),read16(o/"master-frame.png"))
        p=json.loads((moved/"portable.kimo").read_text())
        rel=Path(p["display_finish"]["steps"][0]["path"]);assert not rel.is_absolute()
        pin=moved/rel;original=pin.read_text()
        changed=original.replace("0.18 0.24 0.36","0.19 0.24 0.36",1)
        assert len(original)==len(changed) and original!=changed
        pin.write_text(changed)
        assert not k.call("inspect_display_finish")["ready"]
        rejected=o/"must-not-create.mp4"
        reject(k,"export",path=str(rejected),audio=False)
        assert not rejected.exists()
        res.update(relative_collect_identical=True,changed_lut_rejected_before_encoder=True)
        k.call("set_display_finish",clear=True)
        stills(k,o,"cleared")
        assert np.array_equal(read16(o/"cleared.16.png"),read16(o/"no-profile.16.png"))
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"no-profile.kimo"))
            stills(k,o,"baseline")
            k.call("export",path=str(o/"baseline.mp4"),audio=False,crf=0)
        assert np.array_equal(read16(o/"baseline.16.png"),read16(o/"no-profile.16.png"))
        assert read_raw(o/"baseline.png","rgba")==read_raw(o/"no-profile.png","rgba")
        assert np.array_equal(tifffile.imread(o/"baseline.float.tiff"),work)
        assert read_raw(o/"baseline.mp4","yuv420p")==read_raw(o/"no-profile.mp4","yuv420p")
        res["old_binary_no_profile_pixel_parity"]=True
    else:res["old_binary_no_profile_pixel_parity"]="not run (pass --baseline)"
    (o/"verified.json").write_text(json.dumps(res,indent=2))
    print(json.dumps(res,indent=2))


if __name__=="__main__":main()

#!/usr/bin/env python3
"""Generate beauty, signed native normals and geometry mattes through the Kimo MCP.

Requires compiled Kimo MCP and FFmpeg. For float EXR readback, prefer the
official OpenEXR Python SDK; some FFmpeg builds cannot reliably decode
tiled PIZ and must fail closed rather than supply black pixels. All source
geometry is authored here and rasterized by Kimo; no generated/stock plates.
The signed EXR's RGB is vector data, not color. Treat coverage as the validity
mask (the existing float writer uses the project working-gamut header).
"""
import argparse
import array
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from mcp_client import Kimo

FF = ["ffmpeg", "-nostdin", "-v", "error", "-y"]
W, H = 768, 432


try:
    import OpenEXR as _exr
except ImportError:
    _exr = None

READBACK = (
    "OpenEXR SDK " + getattr(_exr,"__version__","") if _exr
    else "FFmpeg strict EXR decode"
)


def signed_planes(path, w, h):
    if _exr is not None:
        with _exr.File(str(path),separate_channels=True) as f:
            channels = f.channels()
            planes=[]
            for name in "RGBA":
                samples=channels[name].pixels
                assert samples.shape==(h,w) and str(samples.dtype)=="float32", name
                planes.append(array.array("f",samples.ravel()))
            return planes
    # A decoder's successful process exit alone is not a valid proof:
    # older FFmpeg tiled PIZ decoders can log a failed block but return
    # a zeroed partial picture. Treat any error text as a failure.
    result = subprocess.run(
        FF + ["-xerror", "-err_detect", "explode", "-i", str(path),
              "-frames:v", "1", "-f", "rawvideo",
              "-pix_fmt", "gbrapf32le", "pipe:1"], timeout=120,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    if result.returncode or result.stderr.strip():
        raise RuntimeError(
            "EXR readback failed; install/use official OpenEXR SDK: "+
            result.stderr.decode(errors="replace")
        )
    a = array.array("f", result.stdout)
    if sys.byteorder != "little":
        a.byteswap()
    n = w*h
    assert len(a) == 4*n, f"{path}: incomplete float readback"
    return a[2*n:3*n], a[:n], a[n:2*n], a[3*n:]


def setup(c, w, h):
    c("new_project", width=w, height=h, fps=24)
    c("project_set", render_quality="current")
    c("set_color_pipeline", settings={
        "enabled": True, "working_gamut": 0, "input_gamut": 0,
        "input_transfer": 1, "output_gamut": 0, "output_transfer": 1,
        "tone_map": False, "gamut_compress": False,
    })
    return c("add_track")["track_id"]


def normal_checkout(c, clip, path):
    fx = c("add_effect", clip_id=clip, kind="3d_channel_extract", params={
        "channel": 3, "black_point": .5, "white_point": 1,
        "clamp_output": 0, "antialias": 0,
    })["effect_id"]
    r = c("render_float_exr", time=1, path=str(path))
    assert r.get("output_transform_applied") is False
    c("remove_effect", clip_id=clip, effect_id=fx)


def make_scene(c):
    track = setup(c, W, H)
    objects = [
        {"kind": "plane", "object_id": 1, "size": [1350, 1, 1150],
         "pos": [0, 120, 250], "color": [.14, .16, .19], "rough": .8},
        {"kind": "sphere", "object_id": 11, "size": [100, 100, 100],
         "scale": [-1.04, 1.12, .82], "pos": [-165, 4, 36],
         "color": [.15, .7, .88], "rough": .29, "metal": .38},
        {"kind": "rbox", "object_id": 22, "size": [180, 180, 125],
         "round": 22, "rot": [-13, 29, 13], "pos": [35, -3, 15],
         "color": [.95, .36, .11], "rough": .31, "metal": .14},
        {"kind": "capsule", "object_id": 33, "size": [52, 155, 52],
         "rot": [9, -15, -23], "pos": [235, 2, 48],
         "color": [.83, .75, .43], "rough": .25, "metal": .52},
    ]
    lights = [
        {"kind": "directional", "dir": [.55, .85, 1],
         "color": [1, .92, .8], "intensity": 2.2},
        {"kind": "directional", "dir": [-.8, .15, .6],
         "color": [.54, .74, 1], "intensity": .7},
        {"kind": "directional", "dir": [.2, .1, -1],
         "color": [.95, .9, .8], "intensity": .5},
    ]
    c("set_camera", cam_fov=50)
    return c("add_scene3d", track_id=track, start=0, duration=2, config={
        "look": "studio", "tonemap": "neutral", "ssaa": 2,
        "ambient": [.12, .14, .17], "shadows": True, "shadow_soft": 14,
        "ao": .4, "env": .55, "dof": 0, "shutter_deg": 0,
        "objects": objects, "lights": lights,
    })["clip_id"]


def verify_analytic(c, out):
    w = h = 64
    track = setup(c, w, h)
    c("set_camera", cam_fov=90, cam_pan=12)
    def p(x, y):
        return [x, y, .5*x+.25*y]
    # Mirrored nonuniform scale transforms z=.5*x+.25*y to
    # world z=-.125*x+y/24. Analytic face normal points towards eye.
    a, b, d, e = p(-40,-40), p(40,-40), p(40,40), p(-40,40)
    clip = c("add_scene3d", track_id=track, start=0, duration=2, config={
        "look":"studio","ssaa":2, "ao":0, "env":0,
        "shadows":False, "dof":0,"objects":[{
            "kind":"mesh","object_id":1,"scale":[-2,3,.5],
            "tris":[a+b+d,a+d+e],
        }],
    })["clip_id"]
    path = out / "analytic-normal.exr"
    normal_checkout(c, clip, path)
    return verify_analytic_readback(path)


def verify_analytic_readback(path):
    w=h=64
    x,y,z = -.125,1/24,-1.
    length = math.sqrt(x*x+y*y+z*z)
    sn,cs = math.sin(math.radians(12)),math.cos(math.radians(12))
    expected = [(cs*x-sn*z)/length,y/length,(sn*x+cs*z)/length]
    planes = signed_planes(path,w,h)
    sample = [a[(h//2)*w+w//2] for a in planes[:3]]
    err = max(abs(x-y) for x,y in zip(sample,expected))
    assert err < 2e-5, (sample,expected)
    return {"signed_camera_normal_expected":expected,
            "signed_camera_normal_readback":sample, "max_abs_error":err}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary",type=Path)
    p.add_argument("output",type=Path)
    p.add_argument("--verify-existing",action="store_true",
                   help="Read unchanged prior render files and build derived proof/manifest only")
    a = p.parse_args()
    out = a.output.resolve()
    out.mkdir(parents=True,exist_ok=True)
    names = ["beauty.kimo.json","beauty.png","normals-preview.png",
             "signed-normal.exr","coverage.exr","coverage.png",
             "facing-matte.png","comparison.png","analytic-normal.exr",
             "proof.json","README.txt"]
    if a.verify_existing:
        for name in names:
            if name not in ("comparison.png","proof.json","README.txt") and not (out/name).is_file():
                raise FileNotFoundError(out/name)
        analytic=verify_analytic_readback(out/"analytic-normal.exr")
    else:
        for name in names:
            if (out/name).exists():
                raise FileExistsError(out/name)
        os.environ["KIMO_INLINE_IMAGES"]="0"
        os.environ["KIMO_OBSERVE"]="off"
        with Kimo(exe=str(a.binary.resolve()),timeout=120) as k:
            c = k.call
            clip = make_scene(c)
            c("save_project",path=str(out/"beauty.kimo.json"))
            c("render_frame",time=1,path=str(out/"beauty.png"))
            args = dict(channel=3,black_point=0,white_point=1,
                        antialias=1,clamp_output=1)
            fx = c("add_effect",clip_id=clip,kind="3d_channel_extract",
                   params=args)["effect_id"]
            c("render_frame",time=1,path=str(out/"normals-preview.png"))
            c("remove_effect",clip_id=clip,effect_id=fx)
            normal_checkout(c,clip,out/"signed-normal.exr")
            fx = c("add_effect",clip_id=clip,kind="3d_channel_extract",
                   params=dict(channel=4,black_point=0,white_point=1,
                               antialias=0,clamp_output=1))["effect_id"]
            c("render_float_exr",time=1,path=str(out/"coverage.exr"))
            c("render_frame",time=1,path=str(out/"coverage.png"))
            c("remove_effect",clip_id=clip,effect_id=fx)
            c("add_effect",clip_id=clip,kind="normal_direction_matte",params={
                "polar":35,"azimuth":0,"cone_angle":40,"angular_feather":12,
            })
            c("render_frame",time=1,path=str(out/"facing-matte.png"))
            analytic = verify_analytic(c,out)

    # Independent readback of actual signed normals. The non-AA plate selects
    # one defined visibility sample per output pixel and never averages
    # categories or guesses a normal from color.
    nr,ng,nb,_ = signed_planes(out/"signed-normal.exr", W,H)
    coverage = signed_planes(out/"coverage.exr", W,H)[0]
    valid=empty=0
    max_unit_error=0.
    extrema=[[math.inf,-math.inf] for _ in range(3)]
    for x,y,z,cv in zip(nr,ng,nb,coverage):
        assert abs(cv-round(cv)) < 2e-5 and 0 <= round(cv) <= 1
        if cv>.5:
            valid+=1
            max_unit_error=max(max_unit_error,abs(math.sqrt(x*x+y*y+z*z)-1))
            for r,v in zip(extrema,(x,y,z)):
                r[0]=min(r[0],v);r[1]=max(r[1],v)
        else:
            empty+=1
            assert max(abs(x),abs(y),abs(z)) < 2e-5
    assert valid>W*H*.1 and empty>W*H*.02
    assert max_unit_error < 2e-5,max_unit_error
    assert extrema[0][0]<-.25 and extrema[0][1]>.25 and extrema[2][0]<-.95
    subprocess.run(FF+sum([["-i",str(out/f)] for f in
                    ["beauty.png","normals-preview.png","facing-matte.png","coverage.png"]],[])
                    +["-filter_complex","xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0",
                      "-frames:v","1",str(out/"comparison.png")],check=True,timeout=120)
    proof=dict(analytic,readback_method=READBACK,valid_native_normal_pixels=valid,background_pixels=empty,
               max_unit_length_error=max_unit_error,signed_xyz_extrema=extrema,
               resolution=[W,H],normal_coordinates="camera space: +X right, +Y down, +Z away",
               rgb_vector_data=True,coverage_required_for_validity=True,
               images={name:hashlib.sha256((out/name).read_bytes()).hexdigest()
                       for name in names if name.endswith((".png",".exr"))})
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n",encoding="utf-8")
    (out/"README.txt").write_text(
        "Kimo native Scene3D proof (all image panels rendered by Kimo).\n"
        "comparison.png: upper-left beauty; upper-right visualized surface normals; "
        "lower-left real facing-cone selection on the beauty; lower-right coverage.\n"
        "signed-normal.exr stores selected signed XYZ in RGB with a separate validity "
        "plate coverage.exr. Read as raw vector data, ignoring color-space metadata "
        "from the working-float writer and ignoring EXR alpha; no-hit pixels are zero. "
        "The anti-aliased visual preview is not an averaged unit-vector data pass.\n"
        "The analytic sloped plane provides an independent camera-space math oracle. Float readback uses the decoder identified in proof.json. "
        "These are native opaque Scene3D geometry passes, not external EXR AOV parsing, "
        "deep compositing, or a benchmark against competing products.\n",
        encoding="utf-8")
    print(json.dumps(proof,indent=2))

if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Reproduce Kimo-native studio material, depth, ID and motion preview evidence.

Usage: python tools/validation/studio_motion_evidence.py KIMO_MCP NEW_OUTPUT_DIR
All shapes are authored parametric geometry. No external assets or other renderer.
The short H.264 preview is an engineering fixture, not a performance benchmark.
"""
import argparse
import copy
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples"))
from mcp_client import Kimo

OBJECTS = [
    dict(kind="rbox", size=[245,245,116], round=32, pos=[-80,0,40], rot=[-18,28,-18], color=[.055,.34,.9], metal=.48, rough=.24, object_id=101),
    dict(kind="sphere", size=[83,83,83], pos=[72,62,-92], color=[1,.39,.06], metal=.62, rough=.19, object_id=202),
    dict(kind="capsule", size=[36,182,36], pos=[177,-75,14], rot=[-15,18,32], color=[.88,.94,1], metal=.83, rough=.23, object_id=303),
    dict(kind="sphere", size=[27,27,27], pos=[-226,-92,-24], color=[.12,.85,.65], metal=.35, rough=.33, object_id=404),
    dict(kind="sphere", size=[19,19,19], pos=[-160,135,-30], color=[.72,.81,1], metal=.4, rough=.32, object_id=405),
]
STUDIO = dict(ssaa=2, look="studio", tonemap="aces", ambient=[.055,.07,.11], env=.65, ao=0, shadows=False, objects=OBJECTS,
              lights=[dict(kind="directional", dir=[-.6,-.7,-1], color=[.76,.88,1], intensity=2.5),
                      dict(kind="directional", dir=[.8,-.15,-.4], color=[1,.48,.24], intensity=1.5)])

def setup(k, config, width, height, fps, background):
    c = k.call
    c("new_project", width=width, height=height, fps=fps)
    if background:
        track = c("add_track")["track_id"]
        c("add_clip", track_id=track, source_type="solid", color=[.018,.027,.055], start=0, duration=2)
    track = c("add_track")["track_id"]
    return c("add_scene3d", track_id=track, start=0, duration=2, config=config)["clip_id"]

def shot(binary, out, name, effect=None, params=None, background=True):
    with Kimo(str(binary), timeout=180) as k:
        clip = setup(k, STUDIO, 960, 540, 24, background)
        if effect:
            k.call("add_effect", clip_id=clip, kind=effect, params=params)
        k.call("render_frame", time=.5, path=str(out / (name + ".png")))
        k.call("save_project", path=str(out / (name + ".kimo")))

def motion(binary, out):
    config = copy.deepcopy(STUDIO)
    config["ssaa"] = 1
    for o in config["objects"]:
        for p in ["size", "pos"]:
            o[p] = [x*.56 for x in o[p]]
        if "round" in o:
            o["round"] *= .56
        p, r = o["pos"], o.get("rot",[0,0,0])
        o["keys"] = [
            dict(t=0, pos=[p[0]*1.12,p[1]+12,p[2]+22], rot=[r[0],r[1]-18,r[2]-8]),
            dict(t=.9,pos=p,rot=r),
            dict(t=1.8,pos=[p[0]*1.06,p[1]-8,p[2]-8],rot=[r[0]+8,r[1]+24,r[2]+12]),
        ]
    dest=out/"motion.mp4"
    with Kimo(str(binary), timeout=180) as k:
        setup(k, config, 640, 360, 15, True)
        k.call("save_project", path=str(out/"motion.kimo"))
        result = k.call("export", path=str(dest), crf=17)
    probe=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_entries","stream=codec_name,codec_type,width,height,r_frame_rate,nb_frames:format=duration","-of","json",str(dest)]))
    assert len(probe["streams"])==1, probe
    s=probe["streams"][0]
    assert (s["codec_name"],s["width"],s["height"],s["r_frame_rate"],s["nb_frames"])==("h264",640,360,"15/1","30"),probe
    assert float(probe["format"]["duration"])==2.0,probe
    framehashes=subprocess.check_output(["ffmpeg","-v","error","-i",str(dest),"-map","0:v","-f","framemd5","-"],text=True)
    hashes=[line.split(",")[-1].strip() for line in framehashes.splitlines() if not line.startswith("#") and line.strip()]
    assert len(hashes)==len(set(hashes))==30
    return dict(export=result,ffprobe=probe,distinct_decoded_frames=len(set(hashes)))

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path)
    parser.add_argument("output",type=Path)
    a=parser.parse_args()
    binary=a.binary.resolve()
    if not binary.is_file():
        parser.error("Kimo MCP executable missing")
    out=a.output.resolve()
    out.mkdir(parents=True,exist_ok=False)
    shot(binary,out,"studio-beauty")
    shot(binary,out,"studio-camera-z","3d_channel_extract",dict(channel=0,black_point=270,white_point=660,clamp_output=1,antialias=1),False)
    shot(binary,out,"studio-object-202","id_matte",dict(id_selection=202,use_coverage=1),False)
    report=motion(binary,out)
    (out/"verification.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))

if __name__=="__main__":
    main()

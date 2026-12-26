"""Render an original two-stage look on a still via Kimo MCP, then reopen and export.
Usage: python examples/color_shaper_proof.py /path/to/kimo-mcp plate.png output
Requires ffmpeg/ffprobe. Outputs BEFORE / AFTER PNGs, editable .kimo, look, MP4.
The demo color grade assumes an ordinary display-encoded SDR input.
"""
import argparse
import json
from pathlib import Path
import subprocess
from mcp_client import Kimo


def show_look():
    # Deliberately different input ranges so collapsing the two domains fails.
    # The shaper lifts the toe, rolls the shoulder and outputs 2..4. The lattice
    # maps THAT interval to a cool-shadow, copper-highlight display look.
    lines = ["# Tidal print / original synthetic creative look",
             "LUT_1D_SIZE 65", "LUT_1D_INPUT_RANGE 0 1",
             "LUT_3D_SIZE 9", "LUT_3D_INPUT_RANGE 2 4"]
    for i in range(65):
        x=i/64
        y=(x*x*(3-2*x)*.61 + x*.39)*.985+.006
        lines.append(" ".join([f"{2+2*y:.8f}"]*3))
    for b in range(9):
        for g in range(9):
            for r in range(9):
                rgb = [r/8,g/8,b/8]
                y=sum(v*w for v,w in zip(rgb,(.2126,.7152,.0722)))
                shadow=(1-y)**3; h=y**2
                off=(-.016*shadow+.100*h,.024*shadow+.005*h,.063*shadow-.090*h)
                vals=[y+1.12*(v-y)+o for v,o in zip(rgb,off)]
                lines.append(" ".join(f"{v:.8f}" for v in vals))
    return "\n".join(lines)+"\n"


def run(binary, plate, output, video=True):
    output.mkdir(parents=True, exist_ok=True)
    w,h=map(int,subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0",
                 "-show_entries","stream=width,height","-of","csv=p=0",str(plate)],text=True).strip().split(","))
    lut=output/"tidal-print.cube"; lut.write_text(show_look())
    project=output/"Tidal print.kimo"
    with Kimo(str(binary)) as k:
        call=k.call
        call("project_set",width=w,height=h,fps=24)
        track=call("add_track")["track_id"]
        asset=call("import_media",path=str(plate))["asset_id"]
        clip=call("add_clip",track_id=track,source_type="media",asset_id=asset,start=0,duration=3.0)["clip_id"]
        call("render_frame",time=0,path=str(output/"before.png"))
        fx=call("add_effect",clip_id=clip,kind="lut",strings={"path":str(lut)})["effect_id"]
        call("render_frame",time=0,path=str(output/"after.png"))
        for t,v in [(0,0),(.5,0),(2.25,1),(3,1)]:
            call("set_keyframe",clip_id=clip,effect_id=fx,property="intensity",time=t,value=v,ease="in_out")
        call("save_project",path=str(project))
    with Kimo(str(binary)) as reopened:
        reopened.call("load_project",path=str(project))
        reopened.call("render_frame",time=2.5,path=str(output/"reopened.png"))
        if video:
            reopened.call("export",path=str(output/"tidal-print.mp4"),audio=False,crf=17)
    return {"width":w,"height":h,"fps":24,"duration":3,"video":video,
            "same_png_after_reload":(output/"after.png").read_bytes()==(output/"reopened.png").read_bytes()}

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for arg in ("binary","plate","output"): p.add_argument(arg,type=Path)
    p.add_argument("--no-video",action="store_true")
    a=p.parse_args()
    print(json.dumps(run(a.binary.resolve(),a.plate.resolve(),a.output.resolve(),not a.no_video),indent=2))

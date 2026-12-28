#!/usr/bin/env python3
"""Make a silent display-only proof reel from the four genuine native grade
and unity EXRs. Hold each distinct shot sample 2/3 s; not real-time evidence.
This exports an optional human review artifact, not a simulation or oracle.
"""
import argparse
import json
from pathlib import Path
import subprocess

import numpy as np
from PIL import Image,ImageDraw,ImageFont
from chromatic_finish_reference import read_beauty
from chromatic_finish_stock import stocks
from deep_object_sequence_reference import FIRST

def reel(stock,proof,out):
    if out.exists():raise FileExistsError(out)
    metrics=json.loads((proof/"evidence.json").read_text())
    shots=stocks(stock)
    sw,sh=1008,480
    def disp(v):
        x=np.clip(v[:,:,:3],0,1);y=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(255*y)))
    args=["ffmpeg","-v","error","-n","-f","rawvideo","-pixel_format","rgb24","-video_size",f"{sw}x{sh}","-framerate","24","-i","pipe:0","-an","-c:v","libx264","-crf","16","-preset","fast","-pix_fmt","yuv420p","-movflags","+faststart",str(out)]
    frames=[]
    for i,src in enumerate(shots):
        f=f"frame_{FIRST+i:08}.exr"
        beauty=read_beauty(proof/"unity"/f);grade=read_beauty(proof/"grade"/f)
        im=Image.new("RGB",(sw,sh),"#101b25");d=ImageDraw.Draw(im)
        def label(x,y,t,n=15,col="#dee9f3"):d.text((x,y),t,font=ImageFont.load_default(size=n),fill=col)
        label(15,9,"KIMO  /  NATIVE DEEP EXR OBJECT GRADE",15,"#86dcd7");label(15,30,"One wake, viewed through the same colored pane.",23)
        for j,(title,img) in enumerate([("Original CC0 background",src),("Unity: ungraded deep shot",beauty),("Selected boat and wake graded",grade)]):
            x=15+j*332
            label(x,77,title,16,"#f5d8a7")
            p=disp(img);im.paste(p,(x,99))
            im.paste(p.crop((61,50,149,94)).resize((320,160),Image.Resampling.NEAREST),(x,291))
        label(15,457,f"Reviewed frame {FIRST+i}  |  held for inspection  |  authored depth and IDs  |  {metrics['protected'][i]:,} outside-selection pixels unchanged",14,"#add5d4")
        frames.append(im.tobytes())
    assert len(set(frames))==4
    subprocess.run(args,input=b"".join(frame*16 for frame in frames),check=True)
    raw=subprocess.check_output(["ffprobe","-v","error","-show_streams","-print_format","json",str(out)])
    streams=json.loads(raw)["streams"]
    assert len(streams)==1 and streams[0]["codec_type"]=="video" and int(streams[0]["nb_frames"])==64 and streams[0]["r_frame_rate"]=="24/1"
    return dict(width=sw,height=sh,frames=64,unique_native_shot_frames=4,playback_rate="24/1",seconds=64/24,audio_streams=0)
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("stock",type=Path);p.add_argument("proof",type=Path);p.add_argument("output",type=Path)
    a=p.parse_args();print(json.dumps(reel(a.stock.resolve(),a.proof.resolve(),a.output.resolve()),indent=2))

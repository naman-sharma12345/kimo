"""Create a silent, three-pass review loop from a completed native VFR proof.

Left: independent scene-linear reconstruction of the content-verified original
YUV sample. Right: the actual SDK-read native associated render over a checker.
The display transform, 2x enlargement and titles belong only to the review.
"""
import argparse, hashlib, json, subprocess
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw
from managed_native_vfr_stock import expected, inventory, rec709_native, RATE
from managed_vfr_creative_stock import pixels
from verified_vfr_stock import file_sha

def view(rgb):
    gamma=np.where(rgb<=.0031308,12.92*rgb,1.055*np.maximum(rgb,0.)**(1/2.4)-.055)
    return Image.fromarray((255*np.clip(gamma,0.,1.)+.5).astype(np.uint8)).resize((640,360),Image.Resampling.LANCZOS)

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--proof",required=True,type=Path)
    ap.add_argument("--out",required=True,type=Path)
    a=ap.parse_args();root=a.proof.resolve();out=a.out.resolve();result=json.loads((root/"proof.json").read_text())
    assert not result["baseline_refusal_only"] and not out.exists()
    data=result["stock"]; src=root/"reviewed-stock.mp4"; w,h=320,180
    assert file_sha(src)==data["source_sha256"]
    native,_,pts=inventory(src,w,h);assert pts==data["native_PTS"]
    n=w*h*3//2
    y,x=np.indices((h,w));checker=np.where(((x//12+y//12)%2)[...,None],.42,.16)
    originals=[expected(rec709_native(native[i*n:(i+1)*n],w,h),0)[...,:3] for i in range(len(pts))]
    render=[]
    for row in data["outputs"]["associated"]:
        rf,j=row["record"],row["native_ordinal"]
        img=pixels(root/"stock"/"associated"/f"frame_{rf:08}.exr",0,"associated",rf)
        assert hashlib.sha256(img.tobytes()).hexdigest()==row["rgba_sha256"]
        page=Image.new("RGB",(1280,424),(17,24,31));draw=ImageDraw.Draw(page)
        page.paste(view(originals[j]),(0,31));page.paste(view(img[...,:3]+(1-img[...,3,None])*checker),(640,31))
        draw.text((12,9),"ORIGINAL   |   independent reconstruction of verified native picture",fill=(206,218,230))
        draw.text((652,9),"KIMO   |   native scene-linear grade + pixel translation + 37.5% opacity",fill=(255,226,160))
        draw.text((12,402),f"CC0 speedboat  |  record {rf:02d}  |  source PTS {pts[j]:03d} ms",fill=(225,233,241))
        draw.text((652,402),"FLOAT32 associated EXR over checker  |  display-clipped view  |  3-pass loop",fill=(225,233,241))
        render.append(np.asarray(page,dtype=np.uint8))
    rounds=3
    p=subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt","rgb24","-s","1280x424","-r",str(RATE),"-i","-",
        "-an","-sn","-dn","-filter_threads","1","-c:v","libx264","-pix_fmt","yuv420p","-crf","15","-threads:v","1","-movflags","+faststart","-n",str(out)],
        input=b"".join(im.tobytes() for im in render)*rounds,check=True)
    info=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(out)]))["streams"]
    assert len(info)==1 and info[0]["codec_type"]=="video" and info[0]["r_frame_rate"]==str(RATE)
    assert int(info[0]["nb_frames"])==len(render)*rounds
    frames=np.frombuffer(subprocess.check_output(["ffmpeg","-v","error","-i",str(out),"-map","0:v:0","-an","-filter_threads","1","-threads:v","1",
        "-pix_fmt","rgb24","-f","rawvideo","-"]),np.uint8).reshape(-1,424,1280,3)
    assert len(frames)==len(render)*rounds
    errors=[float(np.abs(im.astype(np.int16)-render[i%len(render)].astype(np.int16)).mean()) for i,im in enumerate(frames)]
    assert max(errors)<4.,max(errors)
    print(json.dumps({"sha256":file_sha(out),"frames":len(frames),"fps":str(RATE),"seconds":float(info[0]["duration"]),
                      "streams":len(info),"max_frame_mean_display_RGB_code_error":max(errors),"engine_sha256":result["engine_sha256"]}))
if __name__=="__main__":main()

"""Display-only native VFR exact-clock review; no new pixels claimed as source."""
import argparse, hashlib, json, subprocess
from fractions import Fraction
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw
from managed_vfr_creative_stock import pixels
from managed_native_vfr_stock import RATE,START
from verified_vfr_stock import file_sha

def frame(root,folder,r,i,scale=1):
    ordinal=r["native_ordinals"][i]
    rf=START+i
    image=pixels(root/folder/"associated"/f"frame_{rf:08d}.exr",0,"associated",rf)
    assert hashlib.sha256(image.tobytes()).hexdigest()==r["associated"][i]["rgba_sha256"]
    h,w,_=image.shape
    y,x=np.indices((h,w));check=np.where(((x//12+y//12)%2)[...,None],.42,.16)
    rgb=image[...,:3]+(1-image[...,3,None])*check
    gamma=np.where(rgb<=.0031308,12.92*rgb,1.055*np.maximum(rgb,0.)**(1/2.4)-.055)
    im=Image.fromarray((255*np.clip(gamma,0,1)+.5).astype(np.uint8))
    if scale!=1:im=im.resize((w*scale,h*scale),Image.Resampling.LANCZOS)
    return im,r["native_queries_ticks"][i],r["native_pts"][ordinal]

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--proof",type=Path,required=True);a=ap.parse_args();root=a.proof.resolve()
    proof=json.loads((root/"proof.json").read_text());assert not proof["baseline_refusal_only"]
    exact,frac=proof["broadcast_exact_gap"],proof["fraction_before_boundary"]
    panel=Image.new("RGB",(1280,478),(23,29,38));d=ImageDraw.Draw(panel)
    for row,(folder,r,title) in enumerate([("broadcast-exact-gap",exact,"Exact 960/1001 conform | query steps 40 ms"),
         ("fraction-before-boundary",frac,"Exact 1000/1001 conform | fractional query stays below next PTS")]):
        top=row*239
        d.text((8,top+7),title,fill=(232,239,247))
        for i in range(4):
            pic,tick,pt=frame(root,folder,r,i);panel.paste(pic,(i*320,top+29))
            held=i>0 and r["native_ordinals"][i]==r["native_ordinals"][i-1]
            color=(255,210,107) if held else "white"
            d.text((i*320+5,top+212),f"Record {START+i} | query {tick} ms -> PTS {pt} ms"+(" | HOLD" if held else ""),fill=color)
    p=root/"native-vfr-rational-retime-panel.png";assert not p.exists();panel.save(p)
    # Two actual engine retime sequences at the same record clock. Every
    # source ordinal and fractional query label comes from the checked receipt.
    render=[]
    for i in range(exact["record_count"]):
        page=Image.new("RGB",(1280,424),(17,24,31));d=ImageDraw.Draw(page)
        left,tick,pt=frame(root,"broadcast-exact-gap",exact,i,2)
        j=min(i,frac["record_count"]-1)
        right,t2,p2=frame(root,"fraction-before-boundary",frac,j,2)
        page.paste(left,(0,31));page.paste(right,(640,31))
        d.text((12,9),"KIMO verified original | exact 960/1001 speed",fill=(222,234,245))
        d.text((652,9),"KIMO verified original | exact 1000/1001 speed",fill=(222,234,245))
        d.text((12,402),f"Record {START+i:02d} | source query {tick} ms | native PTS {pt} ms",fill=(255,228,153))
        label=f"Record {START+j:02d} | source query {t2} ms | native PTS {p2} ms"
        if i!=j:label+=" | review hold"
        d.text((652,402),label,fill=(255,228,153))
        render.append(np.asarray(page,dtype=np.uint8))
    movie=root/"native-vfr-exact-retime-review.mp4";count=4*len(render)
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt","rgb24","-s","1280x424","-r",str(RATE),"-i","-","-an","-c:v","libx264","-pix_fmt","yuv420p","-crf","15","-threads:v","1","-movflags","+faststart","-n",str(movie)],input=b"".join(x.tobytes() for x in render)*4,check=True)
    info=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(movie)]))["streams"]
    assert len(info)==1 and info[0]["codec_type"]=="video" and int(info[0]["nb_frames"])==count
    assert info[0]["r_frame_rate"]==str(RATE)
    b=subprocess.check_output(["ffmpeg","-v","error","-i",str(movie),"-map","0:v:0","-an","-filter_threads","1","-threads:v","1","-pix_fmt","rgb24","-f","rawvideo","-"])
    frames=np.frombuffer(b,np.uint8).reshape(-1,424,1280,3);assert len(frames)==count
    error=max(float(np.abs(x.astype(np.int16)-render[i%len(render)].astype(np.int16)).mean()) for i,x in enumerate(frames))
    assert error<4.,error
    print(json.dumps({"panel_sha256":file_sha(p),"reel_sha256":file_sha(movie),"frames":count,"seconds":float(info[0]["duration"]),
                      "max_frame_mean_display_RGB_code_error":error,"engine_sha256":proof["engine_sha256"]}))
if __name__=="__main__":main()

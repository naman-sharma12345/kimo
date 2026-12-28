"""Display-only contact sheet and silent comparison reel from native 10-bit proof."""
import argparse,hashlib,json,subprocess
from pathlib import Path
from bisect import bisect_right
from fractions import Fraction
import numpy as np
from PIL import Image,ImageDraw
from managed_native_vfr_highbit import P420,P422,native,frames
from managed_vfr_creative_stock import pixels
from managed_native_vfr_stock import RATE,START,WORK
from verified_vfr_stock import file_sha

def view(rgb):
    gamma=np.where(rgb<=.0031308,12.92*rgb,1.055*np.maximum(rgb,0)**(1/2.4)-.055)
    return Image.fromarray((255*np.clip(gamma,0.,1.)+.5).astype(np.uint8))

def native_stock(root,proof,i):
    r=proof[P422+"_real"];rf=START+i
    got=pixels(root/(P422+"-real")/"associated"/f"frame_{rf:08}.exr",3,"associated",rf)
    assert hashlib.sha256(got.tobytes()).hexdigest()==r["associated"][i]["rgba_sha256"]
    h,w,_=got.shape;y,x=np.indices((h,w));check=np.where(((x//12+y//12)%2)[...,None],.42,.16)
    return view((got[...,:3]+(1-got[...,3,None])*check) @ np.linalg.inv(WORK).T)

def main():
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--proof",required=True,type=Path)
    a=ap.parse_args();root=a.proof.resolve();p=json.loads((root/"proof.json").read_text())
    panel=Image.new("RGB",(1280,570),(22,29,36));d=ImageDraw.Draw(panel)
    for i,pf in enumerate((P420,P422)):
        src=root/(pf+"-real")/"plain-linear-rec709.exr"
        im=view(pixels(src,0)[...,:3]);panel.paste(im.resize((640,360),Image.Resampling.LANCZOS),(i*640,31))
        d.text((i*640+8,8),f"{pf} | independent verified 10-bit stock derivative",fill=(216,233,247))
    for i,pf in enumerate((P420,P422)):
        r=p[pf+"_synthetic"];s=root/(pf+"-synthetic")/"plain-linear-rec709.exr"
        a0=pixels(s,0);detail=view(a0[12:36,:48,:3]);detail=detail.resize((288,144),Image.Resampling.NEAREST)
        x=i*640;panel.paste(detail,(x,402))
        d.text((x+298,407),f"Authored {pf}",fill=(237,242,247))
        d.text((x+298,429),"Native luma codes 500,501,502,503",fill=(237,242,247))
        for j,v in enumerate(r["low_bit_linear_values"]):
            d.text((x+298,450+j*14),f"{500+j} -> linear {v:.8f}",fill=(255,214,139))
        if pf==P422:d.text((x+298,510),"Every alternating native chroma row retained",fill=(232,244,231))
    d.text((8,550),"Display-only conversion; independent native FLOAT32 evidence is not this display image. Available stock file is 8-bit; this derivative does not establish captured extra detail.",fill=(198,211,225))
    contact=root/"native-10bit-vfr-stock-and-chroma-panel.png";assert not contact.exists();panel.save(contact)

    # Review actual native 10-bit 4:2:2 grade and alpha over checker beside
    # independently reconstructed source working pixels, with exact PTS labels.
    src=root/(P422+"-real-stock.mp4")
    r=p[P422+"_real"];assert file_sha(src)==r["original_sha256"]
    ref=frames(native(src,P422),P422,320,180,3)
    rendered=[]
    for i,query in enumerate(r["retimed_source_queries"]):
        j=bisect_right(r["pts"],Fraction(query))-1;record=START+i
        page=Image.new("RGB",(1280,424),(17,24,31));dr=ImageDraw.Draw(page)
        before=view(ref[j][...,:3] @ np.linalg.inv(WORK).T).resize((640,360),Image.Resampling.LANCZOS)
        after=native_stock(root,p,i).resize((640,360),Image.Resampling.LANCZOS)
        page.paste(before,(0,31));page.paste(after,(640,31))
        dr.text((12,9),"Source | independent 10-bit 4:2:2 reconstruction",fill=(210,227,241))
        dr.text((652,9),"Kimo | native exact retime, grade, pixel crop and 62.5% opacity",fill=(255,224,160))
        dr.text((12,402),f"Record {record:02d} | native query {query} ms | PTS {r['pts'][j]} ms",fill=(226,236,245))
        dr.text((652,402),"Native associated AP1 EXR over checker | Rec709 display view",fill=(226,236,245))
        rendered.append(np.asarray(page,dtype=np.uint8))
    movie=root/"native-10bit-vfr-stock-review.mp4";loops=5;count=len(rendered)*loops
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt","rgb24","-s","1280x424","-r",str(RATE),"-i","-","-an","-c:v","libx264","-pix_fmt","yuv420p","-crf","15","-threads:v","1","-movflags","+faststart","-n",str(movie)],input=b"".join(x.tobytes() for x in rendered)*loops,check=True)
    info=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(movie)]))["streams"]
    assert len(info)==1 and info[0]["codec_type"]=="video" and int(info[0]["nb_frames"])==count and info[0]["r_frame_rate"]==str(RATE)
    b=subprocess.check_output(["ffmpeg","-v","error","-i",str(movie),"-map","0:v:0","-an","-filter_threads","1","-threads:v","1","-pix_fmt","rgb24","-f","rawvideo","-"])
    decoded=np.frombuffer(b,np.uint8).reshape(-1,424,1280,3);assert len(decoded)==count
    err=max(float(np.abs(im.astype(np.int16)-rendered[i%len(rendered)].astype(np.int16)).mean()) for i,im in enumerate(decoded));assert err<4.
    print(json.dumps({"panel_sha256":file_sha(contact),"movie_sha256":file_sha(movie),"frames":count,"seconds":float(info[0]["duration"]),"max_frame_mean_display_RGB_code_error":err,"engine_sha256":p["engine_sha256"]}))
if __name__=="__main__":main()

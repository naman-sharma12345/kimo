#!/usr/bin/env python3
"""Run the native ISO bed acceptance driver, retain BWFs/manifest and plot
actual native audio. Usage: python .../native_sound_bed_panel.py EXE NEW_DIR
Optional proof frontend only; Pillow and ffmpeg must be installed.
"""
import argparse, hashlib, json, math, struct, sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_sound_bed_stdio import proof, Kimo, LAYOUTS

def main():
    args=argparse.ArgumentParser();args.add_argument('exe',type=Path);args.add_argument('output',type=Path)
    a=args.parse_args();exe=a.exe.resolve();out=a.output.resolve();out.mkdir(parents=False,exist_ok=False)
    assets=out/'native-files';assets.mkdir()
    with Kimo(str(exe),timeout=180) as k:result=proof(k,assets)
    with exe.open('rb') as f:build=hashlib.file_digest(f,'sha256').hexdigest()
    result['engine_sha256']=build
    (out/'metrics.json').write_text(json.dumps(result,indent=2)+'\n',encoding='utf8')
    m=json.loads((assets/'float-full'/'manifest.json').read_bytes())
    h=json.loads((assets/'float-headroom'/'manifest.json').read_bytes())
    img=Image.new('RGB',(1550,980),'#0d151d');d=ImageDraw.Draw(img)
    def font(n,bold=False):
        for path in (('DejaVuSans-Bold.ttf' if bold else 'DejaVuSans.ttf'),('arialbd.ttf' if bold else 'arial.ttf')):
            try:return ImageFont.truetype(path,n)
            except OSError:pass
        return ImageFont.load_default(size=n)
    def text(x,y,msg,size=21,color='#ecf3f4',bold=False):d.text((x,y),str(msg),font=font(size,bold),fill=color)
    def card(x,y,w,h):d.rounded_rectangle((x,y,x+w,y+h),15,fill='#17232e',outline='#2c3d4d',width=2)
    cyan='#75d9d7';blue='#7cbcf5';orange='#fec477';gray='#acc0cd'
    text(40,24,'KIMO / NATIVE PRODUCTION SOUND',19,cyan,True)
    text(40,55,'One dialogue edit, three discrete speaker prints',37,bold=True)
    text(40,107,'Actual PCM data, independent original-word/FIR oracle and FFmpeg decode. Technical test signal, not a listening demo.',19,gray)
    for i,outfile in enumerate(m['outputs']):
        x=40+495*i;card(x,165,475,185);text(x+18,184,LAYOUTS[i][1],33,cyan,True)
        text(x+18,232,'  '.join(outfile['speakers']),22,bold=True)
        text(x+18,278,f"0x{outfile['channel_mask']:03X} channel mask    •    48 kHz",18,gray)
        text(x+18,310,f"{outfile['sample_frames']:,} frames, BWF ref {outfile['bwf_time_reference']:,}",16,gray)
    card(40,380,930,493);card(994,380,516,493)
    text(60,402,'What was actually printed into the 7.1 channels',23,bold=True)
    text(60,442,'FLOAT32 • all lanes share the same gain scale • gray line is zero',16,gray)
    row=m['outputs'][2];blob=(assets/'float-full'/row['file']).read_bytes();offset=len(blob)-row['data_bytes']
    vv=[v[0] for v in struct.iter_unpack('<f',blob[offset:])];n=row['sample_frames'];cx0,cx1=120,947
    maxpeak=max(row['sample_absolute_peaks'])
    for ch,label in enumerate(row['speakers']):
        cy=500+ch*47;text(64,cy-13,label,17,cyan,True);d.line((cx0,cy,cx1,cy),fill='#4a626e')
        for x in range(cx1-cx0):
            lo=x*n//(cx1-cx0);hi=(x+1)*n//(cx1-cx0);vs=vv[lo*8+ch:hi*8+ch:8]
            if not vs or max(map(abs,vs))==0:continue
            d.line((cx0+x,cy-int(max(vs)*19/maxpeak),cx0+x,cy-int(min(vs)*19/maxpeak)),fill=(blue if ch<4 else orange))
    text(1014,402,'Independent verification',24,bold=True)
    entries=[(f"{result['native_edits']} actual matched ISO edits",'Five sample-accurate edits, two microphone tracks.'),
             (f"{result['output_files']} BWF files decoded",'All three layouts, integer, float and crop.'),
             (f"{result['independent_and_ffmpeg_verified_data_bytes']:,} exact bytes",'Compared with original source samples and taps.'),
             (f"{result['float_headroom_peak']:.6f} full scale",'Intentional overloaded float center retained.'),
             (f"{result['refusals']} rejected requests",'Includes PCM24 overload and a stale source.')]
    for i,(head,body) in enumerate(entries):
        y=458+78*i;text(1015,y,head,23,cyan,True);text(1015,y+34,body,16,gray)
    text(40,901,'7.1 LFE was explicitly silent; rear and side channels were independently authored. No automatic upmix, Atmos or loudness claim.',18,gray)
    text(40,938,f'Native binary SHA-256: {build[:32]}…',15,gray)
    img.save(out/'native-speaker-bed-proof.png',optimize=True)
    print(out/'native-speaker-bed-proof.png')

if __name__=='__main__':main()

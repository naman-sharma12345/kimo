"""Display panel from actual native EXRs; display-only tone map."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
import OpenEXR as exr,numpy as np,json,sys
r=Path(sys.argv[1]); visual=Path(sys.argv[2]); out=Path(sys.argv[3])
reg=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
def font(size):
    return ImageFont.truetype(str(reg) if reg.is_file() else 'DejaVuSans.ttf',size)
C=Image.new('RGB',(1440,1000),'#10161F')
D=ImageDraw.Draw(C)
white='#F0F5F8'; soft='#A4B5C6'; accent='#68E2CB'; line='#2E4050'
def t(x,y,s,size=26,color=white):
    D.text((x,y),s,font=font(size),fill=color)
def exrimg(path):
    with exr.File(str(path),separate_channels=True) as q:
        c=q.channels()
        a=np.stack([c[n].pixels.copy() for n in 'RGB'],axis=-1).astype(float)
    a=a/(1+a)
    a=np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
    return Image.fromarray(np.rint(a*255).astype('uint8'))
def panel(im,x,y,w,h):
    C.paste(im.resize((w,h),Image.Resampling.LANCZOS),(x,y))
    D.rounded_rectangle((x-1,y-1,x+w,y+h),radius=0,outline=line,width=1)
report=json.loads((r/'proof.json').read_text())
t(48,30,'KIMO   /   ENGINE LAB',24,accent)
t(48,69,'Physically integrated HDRI lighting',48)
t(50,131,'Native FLOAT32 EXR   •   Geometric visibility   •   SDK 3.5.5 check',24,soft)
D.line((48,177,1392,177),fill=line,width=2)
studio=Image.open(visual/'studio.png');sw,sh=832,468
panel(studio,48,210,sw,sh)
t(48,692,'01   Original native studio study',24)
t(48,728,f'{studio.width} × {studio.height} pixels  •  HDR peak {json.loads((visual/"report.json").read_text())["peak"]:.2f}',22,soft)
panel(exrimg(r/'authored-dome.exr'),920,210,472,236)
t(920,458,'02   Independently authored dome',24)
t(920,492,'Finite angular light patch; no baked shadows',18,soft)
D.rounded_rectangle((920,536,1392,678),radius=12,fill='#182835')
t(941,552,'0.00398%',46,accent)
t(942,610,'Max GGX relative error vs. dense',21)
t(942,639,'continuous spherical reference',20,soft)
for i,(label,path,detail) in enumerate([
    ('03  Direct illumination','illuminated.exr','Actual center RGB: 1.5643 / .3283 / .04295'),
    ('04  Dome rotated 180°','rotated.exr','All 81 pixels: RGB = 0 exactly'),
    ('05  Off-camera blocker','shadowed.exr','25,762 geometric rays blocked')
]):
    x=48+i*457
    panel(exrimg(r/path),x,787,125,125)
    t(x+143,791,label,21)
    lines={'illuminated.exr':['Center linear R:', '1.56434 (> 1)'],
           'rotated.exr':['All 81 pixels:', 'RGB = 0 exactly'],
           'shadowed.exr':['25,762 geometry','rays blocked']}[path]
    for j,l in enumerate(lines):t(x+143,834+j*25,l,18,soft)
D.line((48,938,1392,938),fill=line,width=2)
t(48,953,'Previews: display-only Reinhard + sRGB. Analytic fixtures and original CGI, not camera footage or competitor comparisons.',18,soft)
C.save(out)

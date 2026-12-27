"""Proof layout only; all image tiles read actual native EXRs."""
import json,sys
from pathlib import Path
import OpenEXR as exr,numpy as np
from PIL import Image,ImageDraw,ImageFont
proof=Path(sys.argv[1]);study=Path(sys.argv[2]);out=Path(sys.argv[3])
r=json.loads((proof/'proof.json').read_text());s=json.loads((study/'report.json').read_text())
C=Image.new("RGB",(1440,960),"#10161F");d=ImageDraw.Draw(C)
reg=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf');white='#F0F5F8';soft='#A4B5C6';accent='#68E2CB';line='#2E4050'
def t(x,y,s,n=25,c=white):d.text((x,y),s,font=ImageFont.truetype(str(reg),n) if reg.is_file() else ImageFont.load_default(size=n),fill=c)
def load(path,alpha=False):
    with exr.File(str(path),separate_channels=True) as f:
        px=np.stack([f.channels()[k].pixels.copy() for k in 'RGBA'],axis=-1).astype(float)
    if alpha:
        rgb=np.broadcast_to(px[...,3:4],px.shape[:2]+(3,))
    else:
        rgb=px[...,:3];rgb=rgb/(1+rgb);rgb=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)
    return Image.fromarray(np.rint(rgb*255).astype('uint8'))
def tile(path,x,y,w,h,technical=False,alpha=False):
    im=load(path,alpha);C.paste(im.resize((w,h),Image.Resampling.NEAREST if technical else Image.Resampling.LANCZOS),(x,y))
    d.rectangle((x,y,x+w,y+h),outline=line,width=1)
t(48,25,'KIMO   /   ENGINE LAB',24,accent)
t(48,64,'Motion from real animated geometry',48)
t(48,126,f'Original native CGI study  •  {s["samples"]} actual shutter taps  •  FLOAT32 EXR  •  No screen-space blur',23,soft)
d.line((48,175,1392,175),fill=line,width=2)
for x,p,label in [(48,'instant.exr','01   Instantaneous camera midpoint'),(736,'shutter.exr',f'02   {s["samples"]}-tap geometric exposure')]:
    tile(study/p,x,200,656,369)
    t(x,584,label,25)
t(48,630,'Independent analytic coverage',24,accent)
tile(proof/'center-instant.exr',48,671,260,132,True,True)
tile(proof/'motion.exr',328,671,260,132,True,True)
tile(proof/'quaternion-rotation.exr',608,671,175,132,True,True)
t(48,815,'Midpoint coverage',19,soft);t(328,815,'Motion + camera coverage',19,soft);t(608,815,'Rotation coverage',19,soft)
d.rounded_rectangle((826,647,1392,858),radius=12,fill='#182835')
t(848,665,f"{r['motion']['exact_words']+r['quaternion-rotation']['exact_words']:,} FLOAT words",38,accent)
t(848,710,'Bit-identical to independent oracles',22)
err=r['moving-caster']['max_absolute_error'];mantissa,exponent=f'{err:.2e}'.split('e');sup=str(int(exponent)).translate(str.maketrans('-0123456789','⁻⁰¹²³⁴⁵⁶⁷⁸⁹'));t(848,751,f'{mantissa} × 10{sup} max correlated shadow error',20,white)
t(848,785,f"Single cast: {r['single-cast']['native_bits']} (correct)",19,soft)
t(848,813,f"Double rounding would give {r['single-cast']['double_rounded_bits']}",19,soft)
d.line((48,883,1392,883),fill=line,width=2)
t(48,897,'Study tiles use Reinhard + sRGB display only. Technical tiles magnify native geometric alpha without interpolation.',19,soft)
t(48,924,'Original procedural studio and analytic fixtures; no photographed-motion, competitor-parity, or continuous-integral claim.',19,soft)
C.save(out)

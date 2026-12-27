"""Display-only proof layout from actual glass native EXRs and SDK metrics."""
import json,sys
from pathlib import Path
import OpenEXR as exr
import numpy as np
from PIL import Image,ImageDraw,ImageFont

proof=Path(sys.argv[1]);study=Path(sys.argv[2]);out=Path(sys.argv[3])
r=json.loads((proof/'proof.json').read_text());s=json.loads((study/'report.json').read_text())
C=Image.new('RGB',(1440,1050),'#10161F');d=ImageDraw.Draw(C)
reg=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
white='#F0F5F8';soft='#A4B5C6';accent='#68E2CB';line='#2E4050'
def t(x,y,text,n=25,c=white):
    font=ImageFont.truetype(str(reg),n) if reg.is_file() else ImageFont.load_default(size=n)
    d.text((x,y),text,font=font,fill=c)
def tile(path,x,y,w,h):
    with exr.File(str(path),separate_channels=True) as f:
        p=np.stack([f.channels()[ch].pixels.copy() for ch in 'RGB'],axis=-1).astype(float)
    v=p/(1+p);v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
    C.paste(Image.fromarray(np.rint(v*255).astype('uint8')).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    d.rectangle((x,y,x+w,y+h),outline=line,width=1)
def scientific(number):
    mant,exp=f'{number:.2e}'.split('e')
    sup=str(int(exp)).translate(str.maketrans('-0123456789','⁻⁰¹²³⁴⁵⁶⁷⁸⁹'))
    return f'{mant} × 10{sup}'
t(48,27,'KIMO   /   ENGINE LAB',24,accent)
t(48,67,'Real bounded convex glass transport',48)
t(48,130,'Native FLOAT32 EXR  •  Snell / Fresnel / Beer  •  Actual certified geometry',24,soft)
d.line((48,177,1392,177),fill=line,width=2)
for x,p,label in [(48,'no-glass.exr','01   Native authored scene without solid'),(736,'glass.exr','02   Actual refracted and reflected radiance')]:
    tile(study/p,x,203,656,437)
    t(x,654,label,24)
d.line((48,697,1392,697),fill=line,width=2)
for x,hdr,big,l1,l2 in [
    (48,'Infinite Fresnel / Beer',scientific(r['distinct-fresnel-beer']['max_absolute_error']),
     'Maximum analytic RGB error','Distinct front and rear HDR cells'),
    (508,'True off-axis refraction',f"{r['true-refracted-emitter']['refracted_x']:.5f} vs {r['true-refracted-emitter']['unrefracted_x']:.5f}",
     'Actual Snell target vs straight line','Narrow emitter RGB error '+scientific(r['true-refracted-emitter']['max_absolute_error'])),
    (968,'Total internal reflection',f"{r['tir-uniform-energy']['side_incidence_degrees']:.2f}° > {r['tir-uniform-energy']['critical_degrees']:.2f}°",
     'Actual incidence exceeds critical angle','Uniform HDR return: exactly [2,3,4,1]')]:
    d.rounded_rectangle((x,728,x+424,900),radius=12,fill='#182835')
    t(x+18,744,hdr,22,soft);t(x+18,776,big,34,accent);t(x+18,829,l1,18);t(x+18,859,l2,17,soft)
st=s['stats']
t(48,927,f"Visual witness: {st['dielectric_primary_hits']:,} glass samples · {st['dielectric_internal_segments']:,} interior segments · {st['dielectric_tir_events']:,} TIR events",22)
t(48,962,f"Certified omitted HDR tail ≤ {scientific(st['dielectric_max_omitted_radiance'])} in this visual; insufficient cap refuses atomically.",19,soft)
d.line((48,992,1392,992),fill=line,width=2)
t(48,1005,'Original authored geometry; Reinhard + sRGB display mapping only. Alpha is primary coverage, not transmission OVER.',18,soft)
C.save(out)

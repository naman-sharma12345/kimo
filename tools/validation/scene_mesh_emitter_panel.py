"""Actual native mesh emitter proof view; layout/display mapping only."""
import json,sys
from pathlib import Path
import OpenEXR as exr
import numpy as np
from PIL import Image,ImageDraw,ImageFont

proof=Path(sys.argv[1]);study=Path(sys.argv[2]);out=Path(sys.argv[3])
r=json.loads((proof/'proof.json').read_text());s=json.loads((study/'report.json').read_text())
C=Image.new('RGB',(1440,1000),'#10161F');d=ImageDraw.Draw(C)
reg=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
white='#F0F5F8';soft='#A4B5C6';accent='#68E2CB';line='#2E4050'
def t(x,y,text,n=25,c=white):
    font=ImageFont.truetype(str(reg),n) if reg.is_file() else ImageFont.load_default(size=n)
    d.text((x,y),text,font=font,fill=c)
def tile(path,x,y,w,h,technical=False):
    with exr.File(str(path),separate_channels=True) as f:
        p=np.stack([f.channels()[ch].pixels.copy() for ch in 'RGB'],axis=-1).astype(float)
    v=p/(1+p);v=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
    C.paste(Image.fromarray(np.rint(v*255).astype('uint8')).resize((w,h),Image.Resampling.NEAREST if technical else Image.Resampling.LANCZOS),(x,y))
    d.rectangle((x,y,x+w,y+h),outline=line,width=1)
t(48,27,'KIMO   /   ENGINE LAB',24,accent)
t(48,67,'Studio light from actual emitting meshes',48)
t(48,130,'Native FLOAT32 EXR  •  Physical projected area and distance  •  Real finite shadows',24,soft)
d.line((48,177,1392,177),fill=line,width=2)
for x,p,label in [(48,'emission-only.exr','01   Same geometry, emission-only termination'),(736,'mesh-lit.exr','02   Actual direct light from mesh surfaces')]:
    tile(study/p,x,203,656,369)
    t(x,590,label,23)
d.line((48,634,1392,634),fill=line,width=2)
for x,n,p,label in [(48,'finite-lit','finite-lit.exr','Finite visible connection'),
                    (258,'same-emitter-blocker','same-emitter-blocker.exr','Same mesh blocks light'),
                    (468,'beyond-finite-endpoint','beyond-finite-endpoint.exr','Beyond emitter: exact')]:
    tile(proof/p,x,667,186,110,True)
    t(x,792,label,17,soft)
d.rounded_rectangle((698,657,1392,859),radius=12,fill='#182835')
t(721,675,f"{100*r['mesh-transformed']['max_relative_error']:.5f}%",40,accent)
t(721,722,'Max relative continuous GGX surface integral error',22)
t(721,764,f"{r['mesh-world-authored']['exact_rgba_words']} actual FLOAT32 words: transformed = authored world mesh",19)
b=r['same-emitter-blocker']['stats'];t(721,798,f"{b['mesh_blocked_rays']}/{b['mesh_shadow_rays']} same-emitter rays blocked; zero direct RGB",19,soft)
t(721,827,'Unsupported near field / ray budgets fail atomically',18,soft)
st=s['stats']
t(48,872,f"Studio witness: {st['mesh_emitter_triangles']} real emitter triangles · {st['mesh_emitter_samples']} quadrature directions · {st['mesh_shadow_rays']:,} finite rays",22)
t(48,908,f"Actual geometry blocked {st['mesh_blocked_rays']:,} light connections; peak scene-linear RGB {s['peak_lit']:.2f}.",20,soft)
d.line((48,948,1392,948),fill=line,width=2)
t(48,963,'Original authored native geometry; Reinhard + sRGB display mapping only. No indirect bounce or competitor-parity claim.',18,soft)
C.save(out)

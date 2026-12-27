"""Actual native stock composite proof display, no synthetic render pixels."""
import json
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

proof, study, dest = map(Path, sys.argv[1:])
r = json.loads((proof / 'proof.json').read_text())
s = json.loads((study / 'report.json').read_text())
assert r['binary_sha256'] == s['binary_sha256']
C = Image.new('RGB', (1440, 1000), '#10161f')
draw = ImageDraw.Draw(C)
reg = Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
white, soft, accent, line = '#f0f5f8', '#a4b5c6', '#68e2cb', '#2e4050'


def t(x, y, text, size=25, color=white):
    f = ImageFont.truetype(str(reg), size) if reg.is_file() else ImageFont.load_default(size=size)
    draw.text((x, y), text, fill=color,font=f)


def tile(name, x, y, w, h, crop=None, nearest=False):
    im = Image.open(study/name).convert('RGB')
    if crop:
        im=im.crop(crop)
    C.paste(im.resize((w,h),Image.Resampling.NEAREST if nearest else Image.Resampling.LANCZOS),(x,y))
    draw.rectangle((x,y,x+w,y+h),outline=line,width=1)


t(48, 27, 'KIMO   /   VFX LAB',24,accent)
t(48, 67, 'Native 3D compositing on real camera footage',45)
t(48, 128, f"Licensed CC0 aerial plate  •  Native {s['resolution'][0]}×{s['resolution'][1]} scene-linear FLOAT  •  Authored receiver/camera",23,soft)
draw.line((48,177,1392,177),fill=line,width=2)
for x,n,label in [(48,'source.png','01   Original stock plate'),(736,'native-joint.png','02   Actual joint CGI and geometric shadows')]:
    tile(n,x,201,656,369)
    t(x,587,label,22)
draw.line((48,628,1392,628),fill=line,width=2)
tx,ty=s['worst_pixel_xy'];w,h=s['resolution']
# An actual native edge pixel and its immediate neighbors; no interpolation
# at this crop, so the differing sampled coverage is visible directly.
x=max(0,min(tx-10,w-20));y=max(0,min(ty-8,h-16));box=(x,y,x+20,y+16)
t(48,639,'Measured edge crop (20×16 native pixels)',20,soft)
for xx,n,label in [(48,'incorrect-independent-resolve.png','Wrong resolved OVER'),
                   (254,'native-joint.png','Joint native resolve')]:
    tile(n,xx,673,186,149,crop=box,nearest=True)
    t(xx,834,label,18)
tile('actual-difference-heatmap.png',460,673,192,108)
t(460,794,'Actual difference',18)
t(460,819,'bright = larger error',16,soft)
draw.rounded_rectangle((680,640,1392,865),radius=12,fill='#182835')
a=r['joint-rotated']
t(704,654,f"{a['exact_oracle_words']}/{a['total_words']} exact",38,accent)
t(704,700,'Independent geometric and radiance FLOAT32 words',21)
t(704,735,f"Rotated oracle: wrong resolve differs by {a['independent_resolve_max_abs_difference']:.5f}",19,soft)
t(704,767,f"Stock: wrong resolve differs by {s['wrong_independent_resolve_max_abs']:.5f}",19,soft)
t(704,802,f"{s['unchanged_rgba_pixels']:,} original stock RGBA pixels exact",23)
t(704,837,f"{s['wrong_independent_resolve_pixels']:,} stock pixels differ in incorrect resolve",18,soft)
st=s['native_stats']
t(48,880,f"{st['primary_rays']:,} native camera samples · {st['foreground_subsamples']:,} CGI hits · {st['receiver_blocked_rays']:,} blocked receiver light paths",21)
t(48,912,'Stock source: bellergy / CC0 1.0. Explicitly authored finite photo-projection plane, not the sea/camera’s measured geometry.',18,soft)
draw.line((48,948,1392,948),fill=line,width=2)
t(48,963,'Display previews use sRGB clamp only; actual EXRs retain signed/HDR. Wrong reference is a separate deliberately incorrect pass order.',17,soft)
C.save(dest)

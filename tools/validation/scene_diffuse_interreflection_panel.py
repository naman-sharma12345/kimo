"""Actual native diffuse-transport proof display. No pixels are synthesized.

Read official SDK results; display mapping and layout only. Runner:
    python scene_diffuse_interreflection_panel.py PROOF_DIR STUDY_DIR PANEL.png
"""
import json, sys
from pathlib import Path
import OpenEXR as exr
import numpy as np
from PIL import Image, ImageDraw, ImageFont

proof, study, out = map(Path, sys.argv[1:])
result = json.loads((proof / 'proof.json').read_text())
room = json.loads((study / 'report.json').read_text())
assert room['binary'] == result['binary_sha256']
C = Image.new('RGB', (1440, 1000), '#10161f')
d = ImageDraw.Draw(C)
fontpath = Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
white, soft, accent, line = '#f0f5f8', '#a4b5c6', '#68e2cb', '#2e4050'


def t(x, y, label, size=25, color=white):
    font = ImageFont.truetype(str(fontpath), size) if fontpath.is_file() else ImageFont.load_default(size=size)
    d.text((x, y), label, font=font, fill=color)


def tile(path, x, y, w, h, swatch=False):
    with exr.File(str(path), separate_channels=True) as f:
        channels = f.channels()
        px = np.stack([channels[k].pixels.copy() for k in 'RGB'], axis=-1).astype(float)
    assert np.isfinite(px).all() and (px >= 0).all()
    mapped = px / (1 + px)
    mapped = np.where(mapped <= .0031308, 12.92*mapped, 1.055*mapped**(1/2.4)-.055)
    image = Image.fromarray(np.rint(mapped*255).astype('uint8'))
    C.paste(image.resize((w, h), Image.Resampling.NEAREST if swatch else Image.Resampling.LANCZOS), (x, y))
    d.rectangle((x, y, x+w, y+h), outline=line, width=1)


t(48, 27, 'KIMO   /   ENGINE LAB', 24, accent)
t(48, 67, 'Real light bouncing off actual geometry', 48)
with exr.File(str(study/'bounce.exr'), separate_channels=True) as f:
    h, w = f.channels()['R'].pixels.shape
t(48, 130, f'Original native {w}×{h} room  •  Single diffuse interreflection  •  No light added in post', 24, soft)
d.line((48, 177, 1392, 177), fill=line, width=2)
# Room study is shown at its 1.6:1 native aspect ratio.
assert w*5 == h*8, 'choose a 1.6:1 study extent for this panel'
for x, name, label in [(48, 'direct.exr', '01   Direct mesh lighting only'),
                       (736, 'bounce.exr', '02   Direct + one actual diffuse bounce')]:
    tile(study/name, x, 201, 656, 410)
    t(x, 625, label, 23)
d.line((48, 668, 1392, 668), fill=line, width=2)
t(48, 681, 'Independent analytic geometry witness (single FLOAT32 texels)', 20, soft)
for x, name, label in [(48, 'primary-direct-only.exr', 'Direct only'),
                       (250, 'true-diffuse-bounce.exr', 'Actual bounce'),
                       (452, 'true-nearest-backface-blocker.exr', 'Actual nearer blocker')]:
    tile(proof/name, x, 715, 184, 100, True)
    t(x, 826, label, 18)
d.rounded_rectangle((681, 681, 1392, 861), radius=12, fill='#182835')
err = result['true-diffuse-bounce']['max_relative_error']
near = result['true-nearest-backface-blocker']
t(705, 692, f'{100*err:.5f}%', 41, accent)
t(705, 740, 'Max relative independent continuous radiance error', 23)
t(705, 778, f"{near['stats']['indirect_backface_blocks']}/{near['stats']['indirect_rays']} actual bounce rays blocked by nearer geometry", 19, soft)
t(705, 813, f"{result['primary-environment-plus-missing-bounces']['exact_direct_words']} FLOAT32 words exact where every probe misses", 19, soft)
st = room['stats']
t(48, 874, f"Studio witness: {st['indirect_rays']:,} bounce probes  •  {st['indirect_secondary_shadow_rays']:,} real secondary light rays", 22)
t(48, 911, f"All alpha words exact; {room['changed_pixels']:,} pixels gain reflected light. No unoccluded ambient fill.", 20, soft)
d.line((48, 948, 1392, 948), fill=line, width=2)
t(48, 963, 'Untextured opaque materials; bounded one bounce, not general multi-bounce GI. Reinhard + sRGB display only.', 18, soft)
C.save(out)

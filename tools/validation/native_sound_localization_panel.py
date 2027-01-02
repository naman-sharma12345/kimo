#!/usr/bin/env python3
"""Run actual native localization acceptance; retain technical WAV and PNG evidence."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

from PIL import Image, ImageDraw, ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_sound_localization_stdio import Kimo, proof


def digest(p):
    with p.open('rb') as f:
        return hashlib.file_digest(f,'sha256').hexdigest()


def panel(d,metrics,path):
    q=json.loads((d/'localized-rf64'/'manifest.json').read_bytes())
    assert q['shared_me_verified'] and q['original_reference_matched']
    me,original,dub=q['versions']
    assert me['role']=='me' and original['role']=='original' and dub['role']=='dub'
    keys=[dict(layout=r['layout'],data_sha256=r['data_sha256']) for r in me['outputs']]
    assert original['me_payloads']==dub['me_payloads']==keys
    im=Image.new('RGB',(1400,930),'#101720')
    draw=ImageDraw.Draw(im)
    def text(x,y,s,n=23,c='#edf5fb',bold=False):
        fonts=('DejaVuSans-Bold.ttf','arialbd.ttf') if bold else ('DejaVuSans.ttf','arial.ttf')
        for f in fonts:
            try:font=ImageFont.truetype(f,n);break
            except OSError:continue
        else:font=ImageFont.load_default()
        draw.text((x,y),s,font=font,fill=c)
    def box(x,y,w,h):
        draw.rounded_rectangle((x,y,x+w,y+h),12,fill='#1a2939',outline='#32485f',width=2)
    mint='#80e3d0';blue='#8fcaf8';amber='#ffd195';quiet='#adc2d3'
    text(36,25,'KIMO / SOUND LOCALIZATION',21,mint,True)
    text(36,66,'One M&E. Two independently verified versions.',36,bold=True)
    text(36,122,'Reviewed actual FLOAT32 role reels, shared stored neutral base, strict original printmaster match.',21,quiet)
    box(42,176,415,442);box(492,176,415,442);box(942,176,415,442)
    for x,row,title,color in [(42,me,'Music + Effects',mint),(492,original,'Original version',blue),(942,dub,'Dub version',amber)]:
        text(x+18,197,title,28,color,True)
        text(x+18,240,'SAME BWF SAMPLE CLOCK',17,quiet,True)
        for i,(o,name) in enumerate(zip(row['outputs'],('Stereo','5.1(side)','7.1'))):
            y=288+i*100
            text(x+18,y,name,23,bold=True)
            text(x+18,y+34,o['data_sha256'][:21]+'…',16,color)
            text(x+18,y+59,f"Peak: {o['estimated_true_peak_dbtp']:+.3f} dBTP",16,quiet)
    text(42,632,'Actual neutral basis verified for original AND dub by complete PCM payload SHA-256',22,mint,True)
    text(42,675,'Same M&E:  '+ '  /  '.join(k['data_sha256'][:12] for k in keys),20,quiet)
    text(42,719,f"{metrics['verified_bytes']:,} output payload bytes exact against independent words and FFmpeg",24,bold=True)
    text(42,759,f"{metrics['frames']:,} samples/master · {metrics['named_pairs']} speaker correlations · {metrics['over_unity_words']} preserved over-unity words",20)
    text(42,798,f"{metrics['refusals']} invalid cases refused · original reference exact · Linux late mutation: "+('verified refusal' if metrics['late_source_rehash_race'] else 'not requested'),20)
    text(42,855,'Original nonmusical technical fixture; no dialogue extraction, language-neutrality or subjective sound-quality claim.',16,quiet)
    text(42,887,'Native binary SHA-256: '+metrics['engine_sha256'],16,quiet)
    im.save(path,optimize=True)


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path)
    a=p.parse_args();exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve()
    if not exe.is_file() or not os.access(exe,os.X_OK):p.error('native executable required')
    out.mkdir();assets=out/'native-files';assets.mkdir()
    before=digest(exe)
    with Kimo(str(exe),timeout=180) as k:m=proof(k,assets)
    if before!=digest(exe):raise RuntimeError('native binary changed during acceptance')
    m['engine_sha256']=before
    for name in ('localized-riff','localized-rf64','localized-no-reference'):
        root=assets/name
        f=root/'manifest.json'
        manifest=json.loads(f.read_bytes())
        for v in manifest['versions']:
            for o in v['outputs']:
                assert digest(root/v['directory']/o['file'])==o['file_sha256']
        m[name+'_manifest_sha256']=digest(f)
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n')
    panel(assets,m,out/'native-sound-localization-proof.png')
    print(out/'native-sound-localization-proof.png')


if __name__=='__main__':main()

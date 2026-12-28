#!/usr/bin/env python3
"""Retain actual native BW64, official rendered speaker outputs and proof panel."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

from PIL import Image, ImageDraw, ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_adm_objects_stdio import Kimo, proof


def file_hash(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def panel(m,path):
    ear=m['ear'];assert ear and ear['version']=='2.1.0'
    render=ear['outputs']['4+5+0'];flat=ear['outputs']['0+5+0']
    actual=render['anchors'];n=render['frames']
    im=Image.new('RGB',(1500,1020),'#101820');d=ImageDraw.Draw(im)
    def txt(x,y,s,size=22,col='#f1f7fa',bold=False):
        for f in ('DejaVuSans-Bold.ttf','arialbd.ttf') if bold else ('DejaVuSans.ttf','arial.ttf'):
            try:font=ImageFont.truetype(f,size);break
            except OSError:continue
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=col)
    mint='#88e9d6';blue='#90c9fb';amber='#ffd295';muted='#afc5d6'
    txt(42,25,'KIMO / OPEN IMMERSIVE SOUND EXCHANGE',21,mint,True)
    txt(42,65,'Separate sound objects, real height-aware rendering.',39,bold=True)
    txt(42,124,'Native BW64 + ADM v1 → unmodified official EBU ADM Renderer 2.1.0 (4+5+0 and 0+5+0)',23,muted)
    d.rounded_rectangle((40,173,1460,695),14,fill='#1b2b3d',outline='#3a5065',width=2)
    txt(68,192,'Actual rendered speaker anchors',27,bold=True)
    txt(68,233,'The moving object changes output speaker on the exact authored sample boundary.',20,muted)
    txt(68,295,'M+030  /  LEFT',19,blue,True);txt(68,377,'M-030  /  RIGHT',19,blue,True)
    txt(68,459,'U+030  /  HEIGHT LEFT',19,amber,True);txt(68,541,'U-110  /  HEIGHT REAR',19,amber,True)
    channels={'M+030':310,'M-030':392,'U+030':474,'U-110':556}
    xmin,xmax=320,1390
    def xpos(s):return xmin+round((xmax-xmin)*s/n)
    for ch,y in channels.items():d.line((xmin,y,xmax,y),fill='#4b6076',width=2)
    for i in (0,4800,9600,14400):
        x=xpos(i)
        d.line((x,278,x,620),fill='#70859a',width=2)
        txt(max(x-32,322),635,f'{i:,}',16,muted)
    # Display boundary pairs on separate rows so adjacent-sample events
    # do not obscure each other.
    for s,row in actual.items():
        k=int(s);x=xpos(k);y=channels[row['speaker']]
        color=amber if row['speaker'].startswith('U') else mint
        d.ellipse((x-8,y-8,x+8,y+8),fill=color,outline='#ffffff',width=1)
        offset=-82 if k in (4799,9599) else 9
        txt(x+offset,y-34,f"{k:,}",16,color,True)
    txt(42,723,f"{m['payload_bytes']:,} exact untouched/verified native PCM24 object bytes · {m['object_count']} objects · {m['block_count']} authored held blocks",23,bold=True)
    txt(42,765,f"{render['checked_speaker_samples']:,} immersive samples and {flat['checked_speaker_samples']:,} flat-layout anchored samples checked",22)
    txt(42,807,f"Maximum immersive/flat anchor difference: {render['maximum_anchor_pcm24_error']} / {flat['maximum_anchor_pcm24_error']} PCM24 codes  ·  unintended LFE exactly zero",21,mint,True)
    txt(42,849,f"{m['refusals']} native refusal cases · source mutation after staging: "+('rejected' if m['late_source_rehash_race'] else 'not requested'),21)
    txt(42,920,'Original nonmusical technical impulses; no Atmos, full ADM-profile or subjective sound-quality certification.',16,muted)
    txt(42,953,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(path,optimize=True)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary',type=Path);parser.add_argument('new_output_dir',type=Path)
    args=parser.parse_args();exe=args.binary.resolve(strict=True);out=args.new_output_dir.resolve()
    if os.environ.get('KIMO_VERIFY_EAR')!='1':parser.error('set KIMO_VERIFY_EAR=1 in official EAR proof environment')
    out.mkdir();assets=out/'native-files';assets.mkdir()
    before=file_hash(exe)
    with Kimo(str(exe),timeout=180) as k:m=proof(k,assets)
    assert file_hash(exe)==before
    m['engine_sha256']=before
    assert file_hash(assets/'native-adm'/'programme.wav')==m['file_sha256']
    for layout,r in m['ear']['outputs'].items():assert file_hash(assets/(layout+'-ear-render.wav'))==r['file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,out/'native-adm-object-proof.png')
    print(out/'native-adm-object-proof.png')


if __name__=='__main__':main()

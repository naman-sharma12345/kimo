#!/usr/bin/env python3
"""Retain a final native hard-clip recovery proof and measured waveform panel."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_hard_clipping_stdio import Kimo,proof

def digest(p):
    with p.open('rb')as f:return hashlib.file_digest(f,'sha256').hexdigest()

def panel(m,out):
    image=Image.new('RGB',(1560,1000),'#111923');d=ImageDraw.Draw(image)
    def text(x,y,t,n=23,color='#edf5fb',bold=False):
        for f in (('DejaVuSans-Bold.ttf','arialbd.ttf')if bold else ('DejaVuSans.ttf','arial.ttf')):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),t,font=font,fill=color)
    mint='#80ead6';blue='#91caff';amber='#ffd69a';muted='#adc3d5';white='#edf5fb'
    text(34,25,'KIMO / NATIVE RECORDER RESTORATION',21,mint,True)
    text(34,63,'Recover clipped peaks, preserve every untouched sample.',38,white,True)
    text(34,120,'Actual FLOAT32 BWF output · reviewed PCM24 rails · independent constrained least-squares proof',22,muted)
    for j,(rate,case)in enumerate(m['cases'].items()):
        x=34+j*752;y=180;w=740
        d.rounded_rectangle((x,y,x+w,y+420),14,fill='#1b2d40',outline='#41566b',width=2)
        text(x+20,y+16,f'{int(rate)//1000} kHz actual native microphone 2',26,white,True)
        pr=case['preview'];values=pr['source']+pr['clean']+pr['restored'];lo=min(values)-.04;hi=max(values)+.04
        a,b=x+47,x+w-26;top,bot=y+80,y+297
        def coords(v):
            return [(a+i*(b-a)/(len(v)-1),bot-(q-lo)/(hi-lo)*(bot-top))for i,q in enumerate(v)]
        for t in range(5):
            v=lo+(hi-lo)*t/4;yy=bot-(bot-top)*t/4
            d.line((a,yy,b,yy),fill='#41566b',width=1);text(x+7,yy-10,f'{v:.2f}',13,muted)
        for color,series,width in [(blue,pr['clean'],4),(amber,pr['source'],3),(mint,pr['restored'],2)]:
            d.line(coords(series),fill=color,width=width)
        text(x+19,y+316,'Withheld clean',17,blue,True);text(x+217,y+316,'Actual clipped PCM24',17,amber,True);text(x+446,y+316,'Kimo FLOAT32',17,mint,True)
        gains=case['heldout_gains']
        text(x+19,y+362,'Heldout SDR improvement: '+', '.join(f"+{v['heldout_sdr_gain_db']:.2f} dB"for v in gains),24,mint,True)
    text(34,637,f"{m['verified_payload_bytes']:,} actual FLOAT32 bytes exactly match FFmpeg decode",28,white,True)
    text(34,690,f"{m['exact_non_admitted_words']:,} non-admitted sample words bit-exact · {m['reviewed_clipped_samples']:,} independently checked clipped samples",21,mint,True)
    text(34,730,f"Maximum independent reconstruction error {m['max_independent_linear_error']:.3e} · optimizer KKT {m['max_kkt']:.3e}",22,white)
    text(34,770,f"Actual rounded FLOAT32 projected KKT {m['max_rounded_kkt']:.3e} · {m['over_unity_words']:,} retained >1 peak words",22,white)
    text(34,814,f"{m['refusals']} refused cases · "+('late source mutation refused'if m['late_source_rehash_race']else'late race not run')+' · '+('prior destination preserved'if m['competing_destination_preserved']else'competition not run'),22,amber,True)
    text(34,898,'Original nonmusical technical fixtures; modeled reconstruction, not a claim of original signal identity or subjective quality.',16,muted)
    text(34,945,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    image.save(out,optimize=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_DECLIPPING_REFERENCE')!='1':p.error('actual independent SciPy reference required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir();h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    for rate,case in m['cases'].items():
        root=assets/rate/'restored';manifest=json.loads((root/'manifest.json').read_bytes())
        assert digest(root/'manifest.json')==case['manifest_sha256']
        for o in manifest['outputs']:assert digest(root/o['file'])==o['file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,out/'native-hard-clipping-proof.png');print(out/'native-hard-clipping-proof.png')

if __name__=='__main__':main()

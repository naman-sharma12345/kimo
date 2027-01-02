#!/usr/bin/env python3
"""Retain actual native binaural headphone monitor PCM and measured HRIR proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_binaural_monitor_stdio import Kimo,proof

def digest(p):
    with p.open('rb')as f:return hashlib.file_digest(f,'sha256').hexdigest()

def panel(m,out):
    im=Image.new('RGB',(1600,1110),'#111923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#edf5fb',bold=False):
        for f in (('DejaVuSans-Bold.ttf','arialbd.ttf')if bold else ('DejaVuSans.ttf','arial.ttf')):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80ead6';amber='#ffd69a';blue='#91caff';muted='#adc3d5'
    txt(35,25,'KIMO / DISCRETE-TO-BINAURAL HEADPHONE MONITOR',21,mint,True)
    txt(35,65,'Both ears hear every reviewed physical speaker.',38,bold=True)
    txt(35,123,'Actual 5.1 / 7.1 native master PCM · measured separate left/right ear filters · fixed listener monitor',22,muted)
    case=m['cases']['measured-surround71'];by={r['speaker']:r for r in case['cues']}
    for i,name in enumerate(('FL','FR')):
        r=by[name];x=35+i*765;y=178;w=748;d.rounded_rectangle((x,y,x+w,y+405),14,fill='#1b2d40',outline='#41566b',width=2)
        txt(x+18,y+15,('Front LEFT physical speaker' if name=='FL'else'Front RIGHT physical speaker'),26,mint,True)
        txt(x+18,y+56,'Actual emitted ear waveforms of isolated source impulse',18,muted)
        l=r['preview']['left'][:140];rr=r['preview']['right'][:140];mx=max(map(abs,l+rr))*1.1
        a=x+57;b=x+w-20;top=y+101;bot=y+290
        for j in range(5):
            yy=top+j*(bot-top)/4;d.line((a,yy,b,yy),fill='#41566b',width=1);txt(x+5,yy-8,f'{mx*(1-j/2):.03f}',13,muted)
        def pts(v):return[(a+k*(b-a)/(len(v)-1),top+(mx-z)/(2*mx)*(bot-top))for k,z in enumerate(v)]
        d.line(pts(l),fill=blue,width=3);d.line(pts(rr),fill=amber,width=3)
        for peak,color in [(r['actual_left_peak_index'],blue),(r['actual_right_peak_index'],amber)]:
            xx=a+peak*(b-a)/(len(l)-1);d.line((xx,top,xx,bot),fill=color,width=1)
        txt(x+20,y+306,'Left ear',17,blue,True);txt(x+145,y+306,'Right ear',17,amber,True)
        delay=r['right_minus_left_peak_samples'];txt(x+18,y+347,f"Measured peak delay R−L: {delay:+d} samples ({delay/48:+.3f} ms)",21,bold=True)
    txt(35,615,f"{m['verified_payload_bytes']:,} actual FLOAT32 PCM bytes independently decoded incl causal response tails",26,bold=True)
    txt(35,658,f"Whole independent speaker-to-ear convolution max sample error {m['max_independent_pcm_error']:.3e}",23,mint,True)
    txt(35,701,f"{m['actual_exact_crop_cases']} exact full-history crop profiles · {m['actual_over_unity_words']:,} actual over-unity words retained, unclamped",21)
    txt(35,744,f"Actual reopened per-ear and joined 4× peak oracle max error {m['max_independent_peak_error']:.3e}",22,mint,True)
    txt(35,786,f"{m['refusals']} refusals · input source/IR races {'refused' if m['late_source_race'] and m['late_ir_race'] else 'not run'} · competing release {'preserved' if m['competing_destination_preserved'] else 'not run'}",22,amber,True)
    txt(35,859,'Real separate raw ear responses: Gardner & Martin, MIT Media Lab KEMAR (1994), documented horizontal directions.',17,muted)
    txt(35,893,'Explicit 44.1→48 kHz conversion; no mirroring, onset alignment or gain normalization. Diagnostic impulse and broadband nonmusic signals.',17,muted)
    txt(35,928,'Fixed measured reference only: not personalized HRTF, head tracking, subjective localization score, or a theatrical delivery replacement.',17,muted)
    txt(35,1040,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(out,optimize=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_BINAURAL_REFERENCE')!='1'or not os.environ.get('KIMO_KEMAR_ARCHIVE'):p.error('actual licensed measured raw separate-ear reference archive required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir();h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    for name,case in m['cases'].items():
        root=assets/name/'monitor';manifest=json.loads((root/'manifest.json').read_bytes());assert digest(root/'manifest.json')==case['manifest_sha256']
        for o in manifest['outputs']:assert digest(root/o['file'])==o['file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8');panel(m,out/'native-binaural-monitor-proof.png');print(out/'native-binaural-monitor-proof.png')
if __name__=='__main__':main()

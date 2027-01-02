#!/usr/bin/env python3
"""Retain actual native PCM microphone alignment and independent phase proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_mic_phase_alignment_stdio import Kimo,proof

def digest(p):
    with p.open('rb')as f:return hashlib.file_digest(f,'sha256').hexdigest()

def panel(m,out):
    im=Image.new('RGB',(1560,1040),'#111923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#edf5fb',bold=False):
        for f in (('DejaVuSans-Bold.ttf','arialbd.ttf')if bold else ('DejaVuSans.ttf','arial.ttf')):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80ead6';amber='#ffd69a';blue='#91caff';muted='#adc3d5'
    txt(35,24,'KIMO / PRODUCTION MICROPHONE PHASE ALIGNMENT',21,mint,True)
    txt(35,63,'Bring separate microphones into fractional-sample phase.',37,bold=True)
    txt(35,120,'Actual native 48/96 kHz BWF outputs · independent exact 1/256-sample calibration and heldout waveform proof',21,muted)
    case=m['cases']['48000']
    for idx,row in enumerate(case['alignments']):
        ch=row['physical'];x=35+idx*751;y=176;w=739;d.rounded_rectangle((x,y,x+w,y+420),14,fill='#1b2d40',outline='#41566b',width=2)
        txt(x+17,y+14,f"Recorder mic {row['recorder']} / delay {row['delay_samples']:+.3f} samples",24,mint,True)
        txt(x+17,y+49,'Polarity '+('inverted and corrected with permission'if row['polarity']<0 else'preserved'),17,amber if row['polarity']<0 else muted)
        pr=case['previews'][str(ch)];ref=[v*pr['gain']for v in pr['reference']];before=pr['actual_before'];after=pr['actual_after']
        # Plot only a small real waveform fragment to make the before/after
        # timing visible. Reference line scaled for DISPLAY only.
        n=36;ref=ref[:n];before=before[:n];after=after[:n]
        mx=max(abs(v)for v in ref+before+after)*1.10;lo=-mx;hi=mx
        a,b=x+47,x+w-20;top,bot=y+92,y+305
        for j in range(5):
            v=lo+(hi-lo)*j/4;yy=bot-(bot-top)*j/4
            d.line((a,yy,b,yy),fill='#41566b',width=1);txt(x+6,yy-8,f'{v:.2f}',13,muted)
        def coords(v):return[(a+i*(b-a)/(len(v)-1),bot-(q-lo)/(hi-lo)*(bot-top))for i,q in enumerate(v)]
        for color,v,width in [(blue,ref,4),(amber,before,2),(mint,after,2)]:d.line(coords(v),fill=color,width=width)
        txt(x+17,y+318,'Reference (display-scaled)',16,blue,True);txt(x+275,y+318,'Before',16,amber,True);txt(x+390,y+318,'Aligned',16,mint,True)
        txt(x+17,y+357,f"Heldout correlation: {row['before_correlation']:+.5f} → {row['after_correlation']:+.9f}",21,bold=True)
    txt(35,630,f"{m['verified_payload_bytes']:,} actual FLOAT32 bytes exactly match whole FFmpeg decode",27,bold=True)
    txt(35,675,f"{m['exact_reference_passthrough_words']:,} reference/pass-through words bit-exact · {m['exact_target_words']:,} target words exact independent sinc",21,mint,True)
    txt(35,717,f"Maximum independent waveform error {m['max_independent_linear_error']:.3e} · correlation oracle error {m['max_independent_correlation_error']:.3e}",21)
    gains=[v['coherent_waveform_error_reduction_db'] for x in m['cases'].values()for v in x['alignments']]
    txt(35,758,f"Coherent waveform error reduction on known-delay technical fixture: +{min(gains):.2f} to +{max(gains):.2f} dB",22,mint,True)
    txt(35,802,f"{m['refusals']} refused cases · live source mutation {'refused'if m['late_source_race']else'not run'} · competing file {'preserved'if m['competing_destination_preserved']else'not run'}",22,amber,True)
    txt(35,886,'Original nonmusical engineering broadband signal, known fixed delay. No gain normalization, acoustic EQ, drift or original-signal identity claim.',16,muted)
    txt(35,968,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(out,optimize=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_MIC_ALIGNMENT_REFERENCE')!='1':p.error('independent direct native correlation/sinc proof required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir();h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    for rate,case in m['cases'].items():
        root=assets/rate/'aligned';manifest=json.loads((root/'manifest.json').read_bytes())
        assert digest(root/'manifest.json')==case['manifest_sha256']
        for o in manifest['outputs']:assert digest(root/o['file'])==o['file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,out/'native-mic-phase-alignment-proof.png');print(out/'native-mic-phase-alignment-proof.png')
if __name__=='__main__':main()

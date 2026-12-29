#!/usr/bin/env python3
"""Retain actual spectral brush native PCM, independently measured repair and
a before/after spectrogram proof on original nonmusical technical signals."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from surround_spectral_repair_stdio import Kimo,proof,read,repair,SR

def digest(p):
    with p.open('rb')as f:return hashlib.file_digest(f,'sha256').hexdigest()

def spectrogram(data,w,h):
    import numpy as np
    from scipy.signal import stft
    fl=np.frombuffer(data,dtype='<f4').reshape(-1,6)[:,0]
    f,t,z=stft(fl,fs=SR,nperseg=1024,noverlap=768,boundary='zeros')
    d=20*np.log10(np.maximum(np.abs(z[f<=8000,:]),1e-8))
    d=np.flipud(np.clip((d+90)/75,0,1))
    scale=np.array([[13,24,38],[25,66,105],[42,142,173],[115,226,207],[252,219,122]],dtype=float)
    q=d*(len(scale)-1);i=np.minimum(q.astype(int),len(scale)-2);a=q-i
    rgb=(scale[i]*(1-a[...,None])+scale[i+1]*a[...,None]).astype(np.uint8)
    return Image.fromarray(rgb,'RGB').resize((w,h),Image.Resampling.BILINEAR)

def panel(m,assets,out):
    im=Image.new('RGB',(1600,1040),'#111923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#edf5fb',bold=False):
        for f in (('DejaVuSans-Bold.ttf','arialbd.ttf')if bold else ('DejaVuSans.ttf','arial.ttf')):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80ead6';amber='#ffd69a';blue='#91caff';muted='#adc3d5'
    txt(38,26,'KIMO / EDITABLE SPECTRAL REPAIR',21,mint,True)
    txt(38,64,'Paint away moving interference, keep the clean signal.',39,bold=True)
    txt(38,125,'Actual native 5.1 FLOAT32 render · independently measured spectrogram and linked sample-word proof',22,muted)
    # Actual native files, not generated illustration.
    dry=read(assets/'dry.wav')[0];wet=read(assets/'route-repaired.wav')[0]
    for x,raw,title in [(38,dry,'BEFORE / native PCM with swept interference'),(804,wet,'AFTER / native editable spectral brush')]:
        y=180;w=750
        d.rounded_rectangle((x,y,x+w,y+470),12,fill='#1b2d40',outline='#41566b',width=2)
        txt(x+14,y+12,title,23,mint if x>100 else amber,True)
        a,b=x+65,y+63;pw,ph=662,355
        sp=spectrogram(raw,pw,ph);im.paste(sp,(a,b))
        for i in range(5):
            yy=b+ph-i*ph/4
            txt(x+12,yy-9,f'{i*2} kHz',14,muted)
        for i in range(5):
            xx=a+i*pw/4;txt(xx-7,b+ph+10,f'{i*.5:.1f}s',15,muted)
        if x>100:
            # Show the authored core trajectories as fine guide strokes;
            # display only, not part of the spectrogram or audio data.
            for s in repair()['strokes']:
                for side in ('low_hz','high_hz'):
                    pts=[(a+k['sample']/96000*pw,b+ph-k[side]/8000*ph)for k in s['keys']]
                    d.line(pts,fill='#568d91',width=1)
    txt(38,684,f"+{m['heldout_sdr_gain_db']:.2f} dB recovered vs heldout diagnostic signal",29,mint,True)
    txt(38,728,f"Protected tone gain discrepancy: {m['protected_band_max_error_db']:.5f} dB · linked FL/FR gain relation error {m['exact_linked_half_phase_max_error']:.1e}",22)
    txt(38,768,f"{m['verified_full_pcm_bytes']:,} actual FLOAT32 bytes verified · {m['unchanged_words']:,} unaffected words bit-exact",25,bold=True)
    txt(38,808,f"Full independent complex-FFT max linear error {m['independent_max_linear_error']:.3e} · {m['independent_exact_words']:,} exact oracle words",22,mint)
    txt(38,848,f"{m['refusals']} refusals · live source mutation {'refused'if m['late_source_rehash_race']else'not run'} · competing prior file {'preserved'if m['competing_destination_preserved']else'not run'}",23,amber,True)
    txt(38,912,'Original nonmusical technical signals. Exact scoped brush processing, not automatic source separation or subjective studio-quality claims.',16,muted)
    txt(38,968,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(out,optimize=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_SPECTRAL_REFERENCE')!='1':p.error('actual independent complex FFT proof required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir()
    assets=out/'native-files';assets.mkdir();h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,assets,out/'native-spectral-repair-proof.png');print(out/'native-spectral-repair-proof.png')

if __name__=='__main__':main()

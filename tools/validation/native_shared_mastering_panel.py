#!/usr/bin/env python3
"""Retain actual mastered PCM24 localization and independently measured proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_shared_mastering_stdio import Kimo,proof


def digest(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def panel(m,assets,path):
    assert m['exact_external_loudness_reference']
    manifest=json.loads((assets/'mastered-riff'/'manifest.json').read_bytes())
    versions={v['role']:v for v in manifest['versions']}
    im=Image.new('RGB',(1480,1000),'#111923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#edf5fb',b=False):
        for f in ('DejaVuSans-Bold.ttf','arialbd.ttf')if b else ('DejaVuSans.ttf','arial.ttf'):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80ead6';blue='#91caff';amber='#ffd69a';muted='#adc3d5'
    txt(36,25,'KIMO / SHARED LOCALIZATION MASTERING',21,mint,True)
    txt(36,65,'One gain per layout. Every language stays linked.',39,b=True)
    txt(36,126,'Actual PCM24 programme results · independent BS.1770-5/filter/gate + libebur128 and FFmpeg proof.',21,muted)
    d.rounded_rectangle((36,178,1444,628),14,fill='#1b2d40',outline='#41566b',width=2)
    txt(58,197,'Measured loudness before and after the same exact gain',26,b=True)
    columns=[60,255,415,650,885,1135]
    for x,s in zip(columns,('LAYOUT','GAIN (dB)','ORIGINAL IN → OUT','DUB IN → OUT','M&E PEAK dBTP','ABS. GATE BLOCKS')):txt(x,252,s,16,mint,True)
    for i,(decision,name) in enumerate(zip(manifest['layout_decisions'],('Stereo','5.1(side)','7.1'))):
        y=303+92*i
        o=versions['original']['outputs'][i];v=versions['dub']['outputs'][i];me=versions['me']['outputs'][i]
        entries=(name,f"{decision['common_gain_db']:+.3f}",f"{o['input']['integrated_lufs']:.3f} → {o['output']['integrated_lufs']:.3f}",
                 f"{v['input']['integrated_lufs']:.3f} → {v['output']['integrated_lufs']:.3f}",
                 f"{me['output']['estimated_true_peak_dbtp']:+.3f}",
                 f"{o['input']['absolute_gated_blocks']} → {o['output']['absolute_gated_blocks']}")
        for j,(x,s) in enumerate(zip(columns,entries)):txt(x,y,s,22,blue if j==1 else amber if j==4 else '#edf5fb',j in (0,1))
        txt(columns[2],y+31,f"Target {decision['target_lufs']:.1f} ± {decision['tolerance_lu']:.2f} LU",17,muted)
        d.line((58,y+62,1420,y+62),fill='#3e5367',width=1)
    txt(59,585,'Original and dubbed programmes use exactly the same gain as the mastered M&E; no individual limiter or normalization.',18,mint,True)
    a=m['cases']['riff'];b=m['cases']['rf64']
    txt(36,657,f"{m['verified_payload_bytes']:,} actual PCM24 bytes exact across RIFF and RF64",27,b=True)
    txt(36,706,f"Maximum independent LUFS error: {max(a['max_independent_lu_error'],b['max_independent_lu_error']):.2e} LU",21,mint,True)
    txt(36,744,f"Independent finite 4× peak error: {max(a['max_independent_peak_linear_error'],b['max_independent_peak_linear_error']):.2e}  ·  libebur128 difference: {max(a['max_libebur128_lu_difference'],b['max_libebur128_lu_difference']):.3e} LU",20)
    txt(36,787,f"{m['refusals']} refused cases · actual late source mutation: "+('refused'if m['late_source_rehash_race']else'not requested')+' · competing destination: '+('preserved'if m['competing_destination_preserved']else'not requested'),21,amber,True)
    txt(36,830,'M&E-only LFE transient is peak-gated even though both complete programme LFE channels cancel exactly.',21)
    txt(36,913,'Original nonmusical technical fixture. Bounded finite loudness/true-peak measurement, not broadcast delivery certification.',16,muted)
    txt(36,951,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(path,optimize=True)


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_LOUDNESS_REFERENCE')!='1':p.error('independent actual loudness proof required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir()
    h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    for tag in ('riff','rf64'):
        root=assets/('mastered-'+tag);manifest=json.loads((root/'manifest.json').read_bytes())
        for v in manifest['versions']:
            for o in v['outputs']:assert digest(root/v['directory']/o['file'])==o['file_sha256']
        m[tag+'_manifest_sha256']=digest(root/'manifest.json')
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,assets,out/'native-shared-mastering-proof.png')
    print(out/'native-shared-mastering-proof.png')


if __name__=='__main__':main()

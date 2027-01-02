#!/usr/bin/env python3
"""Retain actual protected/elastic native PCM and real CC0 speech proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_elastic_performance_stdio import Kimo,proof

def digest(p):
    with p.open('rb')as f:return hashlib.file_digest(f,'sha256').hexdigest()

def panel(m,out):
    im=Image.new('RGB',(1600,1090),'#111923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#edf5fb',bold=False):
        for f in (('DejaVuSans-Bold.ttf','arialbd.ttf')if bold else ('DejaVuSans.ttf','arial.ttf')):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80ead6';amber='#ffd69a';blue='#91caff';muted='#adc3d5'
    txt(35,25,'KIMO / REVIEWED ELASTIC PERFORMANCE CONFORM',21,mint,True)
    txt(35,65,'Fit dialogue timing without losing protected moments.',38,bold=True)
    txt(35,122,'Native sample anchors · shared pitch-preserving FilmCraft WSOLA · exact protected original sample words',21,muted)
    speech=m['cases']['licensed-speech'];x=35;y=175;w=1530;d.rounded_rectangle((x,y,x+w,y+455),14,fill='#1b2d40',outline='#41566b',width=2)
    txt(x+18,y+15,'Actual CC0 “reported speech” phrase · two explicitly reviewed voiced spans',26,mint,True)
    txt(x+18,y+52,'Blue areas are exact protected speech; mint areas show independently verified elastic target intervals.',18,muted)
    a=x+150;b=x+w-25;mx=max(max(speech['preview'][k]['peaks'])for k in ('original','actual'))
    for i,kind in enumerate(('original','actual')):
        top=y+95+i*137;bot=top+99;data=speech['preview'][kind];total=speech['source_frames']if i==0 else speech['target_frames'];mid=(top+bot)/2
        txt(x+18,top+30,'SOURCE'if i==0 else'CONFORMED',18,blue,True)
        for r in speech['elastic_spans']:
            first=r['source_start']if i==0 else r['target_start'];n=r['source_frames']if i==0 else r['target_frames'];l=a+first*(b-a)/total;rr=a+(first+n)*(b-a)/total
            d.rectangle((l,top,rr,bot),fill='#244e52',outline=mint,width=1)
        for j,v in enumerate(data['peaks']):
            px=a+min(total-1,j*data['hop'])*(b-a)/total;h=v/mx*(bot-top)/2
            d.line((px,mid-h,px,mid+h),fill=blue,width=1)
        txt(a,bot+6,'0 ms',14,muted);txt(b-96,bot+6,f'{total/48:.1f} ms',14,muted)
    for i,r in enumerate(speech['speech_pitch_diagnostic']):
        x0=x+20+i*747;duration=f"{r['source_frames']/48:.1f} → {r['target_frames']/48:.1f} ms"
        txt(x0,y+382,f"Voiced span {i+1}: {duration}",21,bold=True)
        txt(x0,y+413,f"Measured median pitch: {r['source_pitch']['median_hz']:.1f} → {r['actual_pitch']['median_hz']:.1f} Hz",18,mint,True)
    t=m['cases']['technical'];txt(35,655,f"{m['verified_payload_bytes']:,} actual FLOAT32 bytes independently decoded · {m['protected_exact_words']:,} protected exact words",26,bold=True)
    txt(35,698,f"{m['elastic_endpoint_exact_words']:,} exact elastic endpoint words · full independent PCM max error {m['max_independent_pcm_error']:.3e}",21,mint,True)
    txt(35,739,f"Technical fundamental retained at {t['pitch_proof'][0]['actual_fundamental_hz']} Hz · linked microphone half-scale/polarity error {t['shared_mic_phase_max_error']:.1e}",22)
    txt(35,780,f"Actual path full-rate overlap oracle max error {m['max_independent_overlap_error']:.3e} · {m['full_independent_path_replays']} independent path replays",21,mint,True)
    txt(35,821,f"{m['refusals']} expected refusals · late source {'refused'if m['late_source_race']else'not run'} · competing destination {'preserved'if m['competing_destination_preserved']else'not run'}",22,amber,True)
    txt(35,910,'Real spoken phrase: Vealhurl / Lingua Libre, CC0. Original 48 kHz PCM16 exactly lifted to PCM24. Technical fixture nonmusical.',17,muted)
    txt(35,945,'Explicit reviewed timing map; no automatic word/phoneme inference, lip-sync score, voice synthesis or subjective speech quality claim.',17,muted)
    txt(35,1030,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(out,optimize=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_ELASTIC_REFERENCE')!='1' or not os.environ.get('KIMO_ELASTIC_SPEECH_WAV'):p.error('actual licensed speech source and independent path reference are required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir();h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    for name,case in m['cases'].items():
        root=assets/name/'conformed';manifest=json.loads((root/'manifest.json').read_bytes());assert digest(root/'manifest.json')==case['manifest_sha256']
        for o in manifest['outputs']:assert digest(root/o['file'])==o['file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8');panel(m,out/'native-elastic-performance-proof.png');print(out/'native-elastic-performance-proof.png')
if __name__=='__main__':main()

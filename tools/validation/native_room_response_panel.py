#!/usr/bin/env python3
"""Retain actual native measured-IR recovery and complete independent PCM proof."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import sys
from PIL import Image, ImageDraw, ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_room_response_stdio import Kimo,proof,decode

def digest(p):
    with p.open('rb')as f:return hashlib.file_digest(f,'sha256').hexdigest()

def panel(m,assets,out):
    im=Image.new('RGB',(1600,1090),'#111923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#edf5fb',bold=False):
        for f in (('DejaVuSans-Bold.ttf','arialbd.ttf')if bold else ('DejaVuSans.ttf','arial.ttf')):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80ead6';amber='#ffd69a';blue='#91caff';muted='#adc3d5'
    txt(35,25,'KIMO / MEASURED ROOM ACOUSTICS',21,mint,True)
    txt(35,65,'Capture the room, then use its response in sound post.',37,bold=True)
    txt(35,122,'Actual native finite causal FLOAT32 room IR · two reviewed training excitations · independent heldout response',21,muted)
    case=m['cases']['measured_room_simulated_capture'];row=case['rows'][0]
    manifest=json.loads((assets/'measured-room'/'measured'/'manifest.json').read_text())
    h=[v[0]for v in struct.iter_unpack('<f',decode((assets/'measured-room'/'measured'/manifest['outputs'][0]['file']).read_bytes())[b'data'])]
    x=35;y=175;w=748;d.rounded_rectangle((x,y,x+w,y+408),14,fill='#1b2d40',outline='#41566b',width=2)
    txt(x+18,y+15,'Recovered measured studio impulse response',24,mint,True)
    txt(x+18,y+53,'Full 32,768 causal taps · physical response envelope',18,muted)
    # Actual recovered coefficient peak envelope in contiguous 128-sample
    # blocks: every coefficient participates, with log scale for decay.
    levels=[20*math.log10(max(10**-6,max(map(abs,h[i:i+128]))))for i in range(0,len(h),128)]
    a=x+58;b=x+w-20;top=y+104;bot=y+295
    for db in (0,-24,-48,-72,-96,-120):
        yy=top-db/120*(bot-top);d.line((a,yy,b,yy),fill='#41566b',width=1);txt(x+5,yy-8,str(db),13,muted)
    points=[(a+i*(b-a)/(len(levels)-1),top-min(0,max(-120,v))/120*(bot-top))for i,v in enumerate(levels)]
    d.line(points,fill=mint,width=2)
    txt(a,bot+9,'0 ms',14,muted);txt(b-71,bot+9,f'{len(h)/48:.1f} ms',14,muted)
    txt(x+17,y+350,f"Known measured IR relative error: {row['relative_known_ir_error']:.3e}",21,bold=True)
    x=802;w=763;d.rounded_rectangle((x,y,x+w,y+408),14,fill='#1b2d40',outline='#41566b',width=2)
    txt(x+18,y+15,'Heldout waveform: measured vs predicted',24,mint,True)
    txt(x+18,y+53,'Actual derived IR applied to independent excitation',18,muted)
    pr=row['heldout_preview'];u=pr['observed'];v=pr['predicted'];mx=max(map(abs,u+v))*1.1
    a=x+52;b=x+w-20;top=y+104;bot=y+295
    for j in range(5):
        yy=top+j*(bot-top)/4;d.line((a,yy,b,yy),fill='#41566b',width=1);txt(x+6,yy-8,f'{mx*(1-j/2):.3f}',13,muted)
    def pts(z):return[(a+i*(b-a)/(len(z)-1),top+(mx-q)/(2*mx)*(bot-top))for i,q in enumerate(z)]
    d.line(pts(u),fill=blue,width=5);d.line(pts(v),fill=mint,width=2)
    txt(x+16,y+318,'Observed simulated capture',16,blue,True);txt(x+300,y+318,'Prediction from actual native IR',16,mint,True)
    txt(x+17,y+350,f"Full heldout prediction SNR: {row['predictions'][2]['snr_db']:.2f} dB",22,bold=True)
    txt(35,614,f"{m['verified_ir_words']:,} actual IR coefficients · all {m['verified_ir_payload_bytes']:,} bytes independently decoded",27,bold=True)
    txt(35,657,f"Independent full dense + FFT ridge reference max coefficient error: {m['max_independent_tap_error']:.3e}",22,mint,True)
    txt(35,699,f"{m['full_heldout_prediction_words']:,} heldout sample predictions · {m['verified_actual_convolution_bytes']:,} actual Kimo graph PCM bytes",22)
    txt(35,741,f"Actual native convolution maximum linear error: {m['max_actual_convolution_error']:.3e} · exact crop and FFmpeg decode",22,mint,True)
    txt(35,783,f"{m['refusals']} expected refusals · source race {'refused' if m['late_source_race'] else 'not run'} · competing destination {'preserved' if m['competing_destination_preserved'] else 'not run'}",22,amber,True)
    txt(35,861,'Real measured studio RIR: TU Budapest PRAIRE C024 (MIT). Resampled and explicitly cropped; all excitation captures are simulated.',17,muted)
    txt(35,898,'Independent original nonmusical diagnostic excitation. No blind room matching, source recovery or universal room accuracy claim.',17,muted)
    txt(35,1003,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(out,optimize=True)

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_ROOM_RESPONSE_REFERENCE')!='1' or not os.environ.get('KIMO_ROOM_REFERENCE_ARCHIVE'):
        p.error('actual licensed measured-room reference archive and independent FFT proof are required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir();h=digest(exe)
    with Kimo(str(exe),timeout=300)as k:m=proof(k,assets)
    assert digest(exe)==h;m['engine_sha256']=h
    for key,case in m['cases'].items():
        root=assets/('dense'if key=='dense'else'measured-room')/'measured';manifest=json.loads((root/'manifest.json').read_bytes());assert digest(root/'manifest.json')==case['manifest_sha256']
        for row in manifest['outputs']:assert digest(root/row['file'])==row['file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,assets,out/'native-room-response-proof.png');print(out/'native-room-response-proof.png')
if __name__=='__main__':main()

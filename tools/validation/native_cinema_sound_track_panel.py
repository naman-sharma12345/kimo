#!/usr/bin/env python3
"""Retain actual cinema MXF source/reopened SDK/FFmpeg proof and panel."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from native_cinema_sound_track_stdio import Kimo,proof


def digest(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def panel(m,path):
    a,b=m['cases']['riff'],m['cases']['rf64']
    assert a['data_sha256']==b['data_sha256'] and a['asset_uuid']!=b['asset_uuid']
    im=Image.new('RGB',(1440,1000),'#101820');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#f0f6fa',bold=False):
        for f in ('DejaVuSans-Bold.ttf','arialbd.ttf') if bold else ('DejaVuSans.ttf','arial.ttf'):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    mint='#80e9d6';blue='#8fcafa';amber='#ffd298';muted='#adc3d5'
    txt(36,24,'KIMO / DIGITAL CINEMA SOUND TRACK',21,mint,True)
    txt(36,64,'Actual frame-wrapped PCM24 cinema audio.',38,bold=True)
    txt(36,124,'CineCert AS-DCP 2.13.2  ·  SMPTE OP-Atom  ·  24 frames/second  ·  5.1 Configuration 1',23,muted)
    d.rounded_rectangle((36,174,1404,641),14,fill='#1b2d40',outline='#3c5368',width=2)
    txt(59,193,'Every indexed edit unit contains exactly 2,000 samples × 6 speakers × 3 bytes.',24,bold=True)
    txt(59,244,'Actual first PCM24 word per channel after SDK wrapping and independent KLV / FFmpeg verification.',19,muted)
    columns=[90,255,425,595,765,935,1105]
    for x,s in zip(columns,['UNIT','FL','FR','FC','LFE','SL','SR']):txt(x,302,s,20,mint,True)
    for i,e in enumerate(a['edit_unit_detail']):
        y=350+i*43
        txt(columns[0],y,f'{e["edit_unit"]}',21,blue,True)
        for x,v in zip(columns[1:],e['first_words']):txt(x,y,f'{v:+,}',20)
        d.line((58,y+34,1381,y+34),fill='#3b5066')
    txt(58,656,'Actual channel assignment UL:',21,bold=True)
    txt(429,656,a['channel_assignment_ul'],21,amber)
    txt(36,705,f"{m['verified_mxf_pcm_bytes']:,} exact physical PCM bytes across native RIFF and RF64 source wraps",27,bold=True)
    txt(36,751,f"Identical audio SHA-256  {a['data_sha256']}",19,mint)
    txt(36,794,f"{a['edit_units']} edit units per MXF  ·  source originals offline  ·  {m['refusals']} native refusal cases",22)
    txt(36,834,'Live input mutation: '+('refused' if m['late_source_rehash_race'] else 'not requested')+'  ·  competing destination: '+('preserved' if m['competing_destination_preserved'] else 'not requested'),22,amber,True)
    txt(36,925,'Original nonmusical technical signals. Real sound Track File, not a complete DCP or DCI certification.',16,muted)
    txt(36,959,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(path,optimize=True)


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if not os.environ.get('KIMO_ASDCP_BRIDGE') or not os.environ.get('KIMO_ASDCP_BRIDGE_SHA256'):p.error('trusted pinned source-built SDK bridge must be configured')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir()
    h=digest(exe)
    with Kimo(str(exe),timeout=180) as k:m=proof(k,assets)
    assert digest(exe)==h and m['sdk_available']
    m['engine_sha256']=h
    for tag,r in m['cases'].items():
        assert digest(assets/('cinema-'+tag)/'sound.mxf')==r['file_sha256']
        assert digest(assets/('cinema-'+tag+'-ffmpeg.pcm'))==r['data_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n')
    panel(m,out/'native-cinema-sound-track-proof.png')
    print(out/'native-cinema-sound-track-proof.png')


if __name__=='__main__':main()

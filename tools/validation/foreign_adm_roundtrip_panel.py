#!/usr/bin/env python3
"""Retain foreign-EAR to Kimo native object project and actual re-export proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

from PIL import Image, ImageDraw, ImageFont
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'tests'))
from foreign_adm_objects_stdio import Kimo,proof


def digest(p):
    with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()


def panel(m,assets,path):
    ear=m['render_ear'];assert ear and ear['version']=='2.1.0'
    objects=json.loads((assets/'portable-relocated'/'object-map.json').read_bytes())['objects']
    im=Image.new('RGB',(1430,980),'#101923');d=ImageDraw.Draw(im)
    def txt(x,y,s,n=22,c='#eef6fb',bold=False):
        for f in ('DejaVuSans-Bold.ttf','arialbd.ttf') if bold else ('DejaVuSans.ttf','arial.ttf'):
            try:font=ImageFont.truetype(f,n);break
            except OSError:pass
        else:font=ImageFont.load_default()
        d.text((x,y),s,font=font,fill=c)
    cyan='#7ce5d4';blue='#8ecafa';amber='#ffd299';muted='#acc3d5'
    txt(36,23,'KIMO / VERIFIED FOREIGN OBJECT INTERCHANGE',20,cyan,True)
    txt(36,63,'Open the scene. Edit the objects. Return the sound.',36,bold=True)
    txt(36,122,'Independent official EAR metadata → Kimo portable native object project → actual BW64 re-export, rendered by EAR.',20,muted)
    d.rounded_rectangle((36,177,1394,556),13,fill='#1b2c3f',outline='#41576d',width=2)
    txt(59,195,'Actual physical CHNA mapping across toolchains',24,bold=True)
    txt(59,252,'FOREIGN PHYSICAL COLUMN',17,cyan,True)
    txt(512,252,'KIMO TRACK ID',17,blue,True)
    txt(790,252,'EXACT MONO PCM SHA-256',17,amber,True)
    for i,o in enumerate(objects):
        y=304+i*75
        txt(61,y,f"{o['physical_track']}  ·  {o['name']}",22,bold=True)
        txt(61,y+30,o['track_uid']+'  /  '+o['object_id'],16,muted)
        txt(512,y,o['native_track_id'],22,blue,True)
        txt(790,y,o['pcm_sha256'][:32]+'…',18,amber)
        d.line((58,y+62,1370,y+62),fill='#3b5168',width=1)
    txt(59,515,'Foreign XML/CHNA IDs were not Kimo IDs and were not in physical PCM order.',17,muted)
    txt(36,584,'Independent official speaker render equivalence',27,bold=True)
    for i,(layout,r) in enumerate(ear['layouts'].items()):
        y=639+i*53
        txt(40,y,layout,23,cyan,True)
        txt(177,y,f"{r['exact_matched_speaker_samples']:,} samples bit-identical after relocation, native clip split and re-export",21)
    changed=ear['layouts']['4+5+0']['edited_changed_sample_addresses']
    txt(36,765,'Actual explicit height edit: upper-left → upper-right at '+', '.join(map(str,changed)),22,amber,True)
    txt(36,805,f"{m['mono_payload_bytes']:,} exact extracted PCM bytes; unchanged/adapted native exports retain identical sound words.",21)
    txt(36,849,f"{m['refusals']} refusals · late original mutation: "+('rejected' if m['late_source_rehash_race'] else 'not requested'),20)
    txt(36,908,'Original nonmusical impulses. No automatic object-retime, Dolby Atmos or generalized ADM-profile certification.',16,muted)
    txt(36,943,'Native binary SHA-256: '+m['engine_sha256'],16,muted)
    im.save(path,optimize=True)


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('new_output_dir',type=Path);a=p.parse_args()
    if os.environ.get('KIMO_VERIFY_EAR')!='1':p.error('actual official EAR proof required')
    exe=a.binary.resolve(strict=True);out=a.new_output_dir.resolve();out.mkdir();assets=out/'native-files';assets.mkdir()
    h=digest(exe)
    with Kimo(str(exe),timeout=180) as k:m=proof(k,assets)
    assert digest(exe)==h
    m['engine_sha256']=h
    assert digest(assets/'portable-relocated'/'original-offline.bw64.wav')==m['source_file_sha256']
    assert digest(assets/'native-roundtrip'/'programme.wav')==m['roundtrip_file_sha256']
    assert digest(assets/'native-position-edit'/'programme.wav')==m['edited_file_sha256']
    (out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n','utf8')
    panel(m,assets,out/'foreign-adm-roundtrip-proof.png')
    print(out/'foreign-adm-roundtrip-proof.png')


if __name__=='__main__':main()

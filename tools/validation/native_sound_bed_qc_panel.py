#!/usr/bin/env python3
"""Run actual bed QC acceptance, retain all independent and native data,
and plot measured speaker peaks. Original nonmusical technical signals."""
import hashlib,json,os,sys
from pathlib import Path
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2];sys.path.insert(0,str(ROOT/'tests'))
from native_sound_bed_qc_stdio import proof,Kimo
def main():
    exe=Path(sys.argv[1]).resolve();out=Path(sys.argv[2]).resolve();out.mkdir()
    assets=out/'native-files';assets.mkdir()
    with Kimo(str(exe),timeout=180) as k:m=proof(k,assets)
    with exe.open('rb') as f:digest=hashlib.file_digest(f,'sha256').hexdigest()
    m['engine_sha256']=digest;(out/'metrics.json').write_text(json.dumps(m,indent=2)+'\n')
    rows=json.loads((assets/'qc-nominal.json').read_bytes())['outputs']
    floats=json.loads((assets/'qc-float.json').read_bytes())['outputs']
    im=Image.new('RGB',(1560,1100),'#0d141c');d=ImageDraw.Draw(im)
    def F(n,b=False):
        for f in ('DejaVuSans-Bold.ttf' if b else 'DejaVuSans.ttf','arialbd.ttf' if b else 'arial.ttf'):
            try:return ImageFont.truetype(f,n)
            except OSError:pass
        return ImageFont.load_default(size=n)
    fg='#eef6fa';muted='#a7becd';cyan='#7be5d6';blue='#71b6fa';orange='#ffc87d'
    def txt(x,y,s,n=21,col=fg,b=False):d.text((x,y),str(s),font=F(n,b),fill=col)
    def card(x,y,w,h):d.rounded_rectangle((x,y,x+w,y+h),12,fill='#17232f',outline='#354a5b',width=2)
    txt(36,23,'KIMO / INDEPENDENT NATIVE DELIVERY QC',19,cyan,True)
    txt(36,54,'What the delivered samples actually contain',37,fg,True)
    txt(36,108,'Verified native BWF headers, complete payloads, independent peak reconstruction and speaker measurements. No loudness claim.',18,muted)
    for i,row in enumerate(rows):
        x=36+i*503;card(x,151,482,137)
        txt(x+18,169,('Stereo','5.1(side)','7.1')[i],28,fg,True)
        txt(x+18,209,f"Mask 0x{row['channel_mask']:03X}  ·  {len(row['speakers'])} speakers  ·  {len(row['pairs'])} {'pair' if len(row['pairs'])==1 else 'pairs'}",18,cyan)
        txt(x+18,248,f"{row['sample_frames']:,} samples at 48 kHz",17,muted)
    card(36,310,973,521);card(1030,310,494,521)
    txt(56,329,'Actual 7.1 PCM24 sample peaks vs 4× reconstruction',26,fg,True)
    txt(56,367,'Linear amplitude  ·  1.0 = full scale  ·  both LFE and rear speaker tails measured',19,muted)
    x0,x1=145,920;scale=(x1-x0)/1.4
    for level in (0,.25,.5,.75,1,1.25):
        x=x0+int(level*scale);d.line((x,418,x,772),fill='#56707c' if level==1 else '#34495a',width=2 if level==1 else 1);txt(x-17,395,f'{level:g}',14,muted)
    for i,row in enumerate(rows[2]['speakers']):
        y=433+i*42;txt(61,y-3,row['speaker'],20,cyan,True)
        a=row['sample_peak_linear'];b=row['estimated_true_peak_linear']
        if a>0:d.rectangle((x0,y,x0+int(a*scale),y+12),fill=blue)
        if b>0:d.rectangle((x0,y+15,x0+int(b*scale),y+27),fill=orange)
        txt(min(x0+int(b*scale)+8,940),y+7,f'{b:.3f}',15,orange)
    txt(146,787,'■ Sample peak',19,blue,True);txt(390,787,'■ 4× FIR estimator',19,orange,True)
    txt(1050,329,'Verified package facts',27,fg,True)
    entries=[(f"{m['verified_actual_payload_bytes']:,} exact PCM bytes",'Independent original-word + FFmpeg oracle.'),
             (f"{m['named_pairs_per_package']} named correlations",'Per package; constant/silent pairs undefined.'),
             (f"{m['maximum_peak_linear_absolute_error']:.2e} peak amplitude error",'Compared with independent finite convolution.'),
             (f"{m['refusals']} rejected QC cases",'Incorrect metadata, hashes and speaker gates.'),
             ('Original sources offline','Delivery QC never pretends to replay source edits.')]
    for i,(a,b) in enumerate(entries):
        y=389+i*80;txt(1050,y,a,24,cyan,True);txt(1050,y+34,b,16,muted)
    card(36,852,1488,157)
    n=m['pcm24'];f=m['float32'];txt(56,870,'Why actual reconstruction matters',26,fg,True)
    lfe=rows[2]['speakers'][3]
    txt(58,919,f"LFE: sample {lfe['sample_peak_linear']:.6f} → estimated true peak {lfe['estimated_true_peak_linear']:.6f}",21,orange,True)
    txt(58,958,f"BR from final samples: incomplete {n['BR_no_tail_peak']:.6f} → complete {n['BR_tail_peak']:.6f}",19,muted)
    txt(864,919,f"FLOAT32 BR: {f['BR_tail_peak']:.6f} estimated peak",21,cyan,True)
    txt(864,958,'Actual rejected late mutation' if m['late_member_rehash_race'] else 'Full final member rehash',19,muted)
    txt(36,1040,'Native binary SHA-256 '+digest[:32]+'…  ·  Technical nonmusical fixture; finite estimator, not certified sound pressure.',17,muted)
    im.save(out/'native-bed-qc-proof.png',optimize=True)
    print(out/'native-bed-qc-proof.png')
if __name__=='__main__':main()

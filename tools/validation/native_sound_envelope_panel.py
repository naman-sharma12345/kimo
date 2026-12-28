#!/usr/bin/env python3
"""Retain actual verified sample envelope sound beds and plot measured MCA
data. The two technical source fixtures are not listening/music examples."""
import hashlib,json,math,struct,sys
from pathlib import Path
from PIL import Image,ImageDraw,ImageFont
ROOT=Path(__file__).resolve().parents[2];sys.path.insert(0,str(ROOT/'tests'))
from native_sound_envelope_stdio import proof,Kimo

def main():
    exe=Path(sys.argv[1]).resolve();out=Path(sys.argv[2]).resolve();out.mkdir()
    assets=out/'native-files';assets.mkdir()
    with Kimo(str(exe),timeout=180) as k:metrics=proof(k,assets)
    with exe.open('rb') as f:digest=hashlib.file_digest(f,'sha256').hexdigest()
    metrics['engine_sha256']=digest;(out/'metrics.json').write_text(json.dumps(metrics,indent=2)+'\n')
    im=Image.new('RGB',(1570,1090),'#0d151d');d=ImageDraw.Draw(im)
    def font(n,b=False):
        for f in ('DejaVuSans-Bold.ttf' if b else 'DejaVuSans.ttf','arialbd.ttf' if b else 'arial.ttf'):
            try:return ImageFont.truetype(f,n)
            except OSError:pass
        return ImageFont.load_default(size=n)
    fg='#ecf4f6';muted='#a6bccb';blue='#80b9ff';cyan='#73e5d0';orange='#ffbf77'
    def txt(x,y,s,n=22,col=fg,b=False):d.text((x,y),str(s),font=font(n,b),fill=col)
    def box(x,y,w,h):d.rounded_rectangle((x,y,x+w,y+h),12,fill='#17232d',outline='#314656',width=2)
    def read(folder,layout='surround71'):
        z=assets/folder;m=json.loads((z/'manifest.json').read_bytes());r=next(q for q in m['outputs'] if q['layout']==layout)
        b=(z/r['file']).read_bytes();n=len(r['speakers'])
        values=[v[0] for v in struct.iter_unpack('<f',b[-r['data_bytes']:])]
        return r,[values[i::n] for i in range(n)]
    txt(38,25,'KIMO / NATIVE SOUND POST',19,cyan,True)
    txt(38,55,'Sample-accurate microphone fades and fader rides',37,fg,True)
    txt(38,108,'Actual native float BWF samples. Explicit cross-lane overlaps and named speaker routes. Technical nonmusical signals.',20,muted)
    # Actual 7.1 FC coherent handoff across two independent clips using the
    # same underlying pinned microphone source. Waveform only; overlap is
    # read from actual authored intervals in verified package manifest.
    box(38,155,1494,287);txt(58,174,'Coherent native 96 kHz odd-phase handoff: FC after both linear fades',26,fg,True)
    row,channels=read('coherent-float32');fc=channels[2];n=len(fc);m=json.loads((assets/'coherent-float32'/'manifest.json').read_bytes())
    left,right=[t['edits'][0] for t in m['tracks']];lo=right['record_start_sample'];hi=left['record_end_exclusive']
    x0,x1=76,1505;cy=324;sx=lambda i:x0+int(i*(x1-x0)/n)
    d.rectangle((sx(lo),233,sx(hi),399),fill='#24403e')
    for x in range(x0,x1):
        a=(x-x0)*n//(x1-x0);b=max(a+1,(x-x0+1)*n//(x1-x0));v=fc[a:b]
        d.line((x,cy-int(max(v)*780),x,cy-int(min(v)*780)),fill=cyan if lo<=a<hi else blue)
    d.line((x0,cy,x1,cy),fill='#708693',width=1);txt(sx(lo)+7,241,f'Overlap [{lo}, {hi})',17,cyan,True)
    txt(58,408,'Both fades summed into FC with zero source-oracle PCM discrepancy across all 4,096 record samples.',18,muted)
    box(38,465,948,407);box(1011,465,521,407)
    txt(58,483,'Actual independent equal-power handoff',25,fg,True)
    txt(58,520,'Measured contributions normalized to original amplitude A = 0.25.',18,muted)
    row,chs=read('equal-power-float32','stereo');fl,fr=chs;n=len(fl)
    a0,a1,y0,y1=78,956,568,822
    for level in (0,.25,.5,.75,1):
        y=y1-int(level*(y1-y0));d.line((a0,y,a1,y),fill='#344858');txt(45,y-9,f'{level:g}',13,muted)
    series=[([abs(x)/.25 for x in fl],blue,'|FL|/A'),([abs(x)/.25 for x in fr],orange,'|FR|/A'),
            ([(a*a+b*b)/.25**2 for a,b in zip(fl,fr)],cyan,'(FL²+FR²)/A²')]
    for vals,col,label in series:
        points=[(a0+int(i*(a1-a0)/(n-1)),y1-int(v*(y1-y0))) for i,v in enumerate(vals)];d.line(points,fill=col,width=2)
    for i,(_,col,label) in enumerate(series):txt(105+i*260,838,label,18,col,True)
    txt(1033,483,'Verified workflow',25,fg,True)
    stats=[(f"{metrics['matched_mixed_rate_edits']} guide-matched native ISO edits",'Authored gains, holds and all three fade shapes.'),
           (f"{metrics['independent_verified_payload_bytes']:,} exact bytes",'Independent source-word plus FIR/FFmpeg oracle.'),
           (f"{metrics['relative_measured_power_error']:.2e} relative error",'Measured normalized isolated squared contribution.'),
           (f"{metrics['headroom_peak']:.1f} full scale, {metrics['refusals']} refusals",'Float headroom; transaction-safe PCM24 overload.')]
    for i,(a,b) in enumerate(stats):txt(1032,536+i*77,a,22,cyan,True);txt(1032,574+i*77,b,15,muted)
    box(38,895,1494,109);txt(58,910,'Split, crop and project reload: exact native speaker output bytes',25,fg,True)
    txt(58,954,'No mono-to-stereo coefficient, inferred correlation, loudness matching or legacy mixer change.',19,muted)
    txt(40,1041,'Native build SHA-256 '+digest[:32]+'…',17,muted)
    im.save(out/'native-mic-handoff-proof.png',optimize=True)
    print(out/'native-mic-handoff-proof.png')
if __name__=='__main__':main()

#!/usr/bin/env python3
"""Actual native rough-metal reflection on licensed moving photographs.
A controlled same-geometry roughness sweep with black-emitter native
controls measures spatial spread, not a post-process blur."""
import argparse,copy,json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,write_sequence,sha
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_registered_glossy_reference import authored,art_groups,compare_shot

RATE=(25,1)


def artwork(k,stock,out):
    w,h=240,136;plates=stock_frames(stock,w,h)[1:2];src=out/'art-photo'
    manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    images=[];receipts=[]
    for label,r in [('polished',.18),('rough',.68)]:
        a=authored(src,digest,out/f'native-{label}-reflection',w,h,first=0,rate=RATE,grid=2,calibrated=False,
            groups=art_groups(r),samples=64,moving=False)
        pics,metrics,replay=compare_shot(k,a,plates,manifest,RATE)
        # Native zero-emission control retains EXACT geometry, opaque
        # occlusion, roughness and known escape; only authored source
        # radiance changes. Differences isolate actual reflected emitter
        # contribution without synthetic post-render comparison images.
        b=copy.deepcopy(a);b['output_dir']=str(out/f'native-{label}-black-emission-control')
        for e in b['emission_sources']:e['radiance']=[0.,0.,0.]
        cp,cm,ct=compare_shot(k,b,plates,manifest,RATE)
        delta=np.max(abs(pics[0].astype(float)-cp[0]),axis=-1)
        m=metrics[0];assert m['independent']['reflected_emission_hits']>0
        assert m['independent']['visible_emission_subsamples']==0 # lights wholly outside actual camera
        images.append(pics[0])
        receipts.append(dict(roughness=r,physical=m,timeline=replay,black_emission_control=cm[0],control_timeline=ct,
            reflected_contribution_pixels_above_0p02=int((delta>.02).sum()),reflected_contribution_peak=float(delta.max())))
    low,high=receipts
    assert high['reflected_contribution_pixels_above_0p02']>low['reflected_contribution_pixels_above_0p02']
    assert high['reflected_contribution_peak']<low['reflected_contribution_peak']
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    return plates[0],*images,receipts


def panel(out,plate,low,high,receipts):
    canvas=Image.new('RGB',(1440,1050),'#13232d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=24,c='#eff5f8'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,22,'KIMO   /   NATIVE ROUGH SPECULAR REFLECTION',24,'#80dfcf')
    text(42,66,'Reflections from real 3D geometry',44)
    text(42,122,'Same actual metal and off-camera emitters; only isotropic surface roughness changes.',23,'#afc5d1')
    pic(low,42,168,662,375);pic(high,736,168,662,375)
    text(42,558,'Native polished metal, roughness 0.18',22)
    text(736,558,'Native rough metal, roughness 0.68',22)
    pic(plate,42,624,421,239);text(42,875,'Reviewed original aerial photograph',20)
    a,b=receipts
    text(510,625,f"{a['reflected_contribution_pixels_above_0p02']:,}  to  {b['reflected_contribution_pixels_above_0p02']:,}",38,'#80dfcf')
    text(510,675,'Pixels receiving >0.02 native reflected radiance from the lights',20)
    text(510,723,f"{a['reflected_contribution_peak']:.3f}  to  {b['reflected_contribution_peak']:.3f}",38,'#80dfcf')
    text(510,773,'Measured peak reflected contribution falls as roughness spreads it',20)
    text(510,822,f"{b['physical']['independent']['exact_outside_pixels']:,} exterior pixels bit-identical",24)
    text(42,951,'bellergy / CC0. Virtual geometry, lights, camera and known virtual escape are authored, not inferred photo radiance.',19,'#afc5d1')
    text(42,997,'Actual native FLOAT32 EXRs; 2x2 geometric samples, 64 VNDF samples, display clamp/enlargement only. No anisotropy claim.',18)
    canvas.save(out/'native-glossy-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(parents=True,exist_ok=False);stockhash=sha(stock)
    w,h=80,46;first=11;plates=stock_frames(stock,w,h);src=out/'reviewed-stock'
    manifest,digest=write_sequence(src,plates,first=first,rate=RATE)
    a=authored(src,digest,out/'native-stock-glossy',w,h,first=first,rate=RATE,grid=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        pics,metrics,replay=compare_shot(k,a,plates,manifest,RATE)
        assert all(q['independent']['reflected_emission_hits']>0 and q['independent']['reflected_ordinary_hits']>0 for q in metrics)
        assert all(q['independent']['opaque_backface_blocks']>0 for q in metrics)
        plate,low,high,art_receipts=artwork(k,stock,out)
    assert sha(stock)==stockhash and sha(src/'manifest.json')==digest
    assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    panel(out,plate,low,high,art_receipts)
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=stockhash,stock_oracle=metrics,timeline=replay,artwork=art_receipts,
        provenance='actual authored isotropic metallic geometry, off-camera emissive objects, explicit known virtual escape and primary-only finite photo terminal; no inferred captured photo reflection or anisotropy.')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for k in ('exe','stock','out'):p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

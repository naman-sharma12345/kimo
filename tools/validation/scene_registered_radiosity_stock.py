#!/usr/bin/env python3
"""Native multibounce diffuse art and actual licensed moving plates.
Authored opaque finite patches and explicit known photo receiver; no
measured scene albedo, unseen light or full path-tracer claim."""
import argparse,json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,write_sequence,sha
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_registered_radiosity_reference import authored,art_groups,compare_shot,control_no_reflection,photo_oracle

RATE=(25,1)


def artwork(k,stock,out):
    w,h=240,136;plates=stock_frames(stock,w,h)[1:2];src=out/'art-photo'
    manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    a=authored(src,digest,out/'native-multibounce-art',w,h,first=0,rate=RATE,grid=2,calibrated=False,groups=art_groups())
    pics,metrics,replay,proof,ind=compare_shot(k,a,plates,manifest,RATE)
    b=control_no_reflection(a,out/'native-emission-only-art')
    controls,cm,cr,cp,ci=compare_shot(k,b,plates,manifest,RATE)
    assert cm[0]['independent']['photo_lit_subsamples']==0
    # Both actual visible neutral diamond patches have no direct emission
    # or first reflection. Their genuine second-and-later bounce light is
    # visible on camera. The separate off-camera diffuse reflectors add
    # radiance to otherwise untouched photographed receiver points.
    assert np.all(ind['first'][-2:]==0.) and np.all(ind['sol'][-2:]>0.)
    direct=controls[0];art=pics[0];plate=plates[0]
    _,counts,mask=photo_oracle(b,plate,ci,cp['actual']['discrete_radiance_error_upper'])
    photo_only=~np.any(mask,axis=-1)
    delta=np.max(abs(art.astype(float)-direct),axis=-1)
    photo_changed=int(np.count_nonzero(photo_only&(delta>1e-5)))
    assert photo_changed>500 and metrics[0]['independent']['visible_reflected_patch_subsamples']>200
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    return plate,direct,art,dict(physical=metrics[0],timeline=replay,solution=proof,control_physical=cm[0],
        control_timeline=cr,control_solution=cp,photo_only_changed_pixels=photo_changed,
        substantial_control_difference_pixels=int((delta>1e-5).sum()),neutral_diamond_first_reflection=ind['first'][-2:].tolist(),
        neutral_diamond_converged_radiance=ind['sol'][-2:].tolist())


def panel(out,plate,direct,art,m):
    canvas=Image.new('RGB',(1440,1090),'#13222c');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=24,c='#eff5f8'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,23,'KIMO   /   NATIVE MULTI-BOUNCE DIFFUSE LIGHT',24,'#80dfcf')
    text(42,68,'Light that actually bounces',45)
    text(42,124,'Finite emissive patches, real opaque visibility, reciprocal diffuse light exchange and certified discrete convergence.',22,'#afc5d1')
    pic(direct,42,169,662,375);pic(art,736,169,662,375)
    text(42,558,'Native emission only: neutral diamond stays black',22)
    text(736,558,'Native multibounce: diamond and original photo receive spill',21)
    pic(plate,42,625,432,245)
    text(42,882,'Reviewed original aerial photograph',20)
    a=m['solution']['actual'];p=m['physical']['independent'];s=a['discrete_radiance_error_upper']
    text(510,620,f"{m['photo_only_changed_pixels']:,}",43,'#80dfcf')
    text(510,675,'Photographed-only pixels receive new reflected light',21)
    text(510,718,f"{p['exact_outside_pixels']:,}",41,'#80dfcf')
    text(510,770,'Exterior original pixels bit-identical',21)
    text(1050,620,f"{a['iterations']}",40,'#80dfcf')
    text(1050,675,'Actual diffuse iterations',21)
    text(1050,719,f"{s:.2e}",36,'#80dfcf')
    text(1050,770,'Certified discrete error',21)
    text(510,835,'No direct source-to-diamond link; the first bounce there is exactly zero.',20)
    text(42,970,'bellergy / CC0. Emitters, reflectors, camera, geometry and finite photo receiver are authored, not recovered from the photograph.',19,'#afc5d1')
    text(42,1018,'Actual native FLOAT32 EXRs, 2x2 physical samples, display clamp/enlargement only. Bound is for the represented discrete system.',19)
    canvas.save(out/'native-radiosity-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(parents=True,exist_ok=False);source_sha=sha(stock)
    w,h=80,46;first=11;plates=stock_frames(stock,w,h);src=out/'reviewed-stock'
    manifest,digest=write_sequence(src,plates,first=first,rate=RATE)
    a=authored(src,digest,out/'native-stock-radiosity',w,h,first=first,rate=RATE,grid=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        pics,metrics,replay,proof,ind=compare_shot(k,a,plates,manifest,RATE)
        assert all(q['independent']['visible_reflected_patch_subsamples']>0 and q['independent']['photo_lit_subsamples']>0 for q in metrics)
        b=control_no_reflection(a,out/'native-stock-emission-only')
        direct,cm,cr,cp,ci=compare_shot(k,b,plates,manifest,RATE)
        assert all(q['independent']['photo_lit_subsamples']==0 for q in cm)
        plate,control,art,art_metrics=artwork(k,stock,out)
    assert sha(stock)==source_sha and sha(src/'manifest.json')==digest
    assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    panel(out,plate,control,art,art_metrics)
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,stock_oracle=metrics,timeline=replay,solution=proof,
        control_stock=cm,control_timeline=cr,control_solution=cp,artwork=art_metrics,
        provenance='explicit opaque diffuse native geometry and emissive radiance, finite known photograph receiver; no unknown photo emitter, measured geometry or full continuous global illumination guarantee.')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for k in ('exe','stock','out'):p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

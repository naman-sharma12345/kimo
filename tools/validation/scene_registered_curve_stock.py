#!/usr/bin/env python3
"""Actual opaque native curve strands over real licensed stock; independent
finite geometry and visibility. Authored filament sculpture, not inferred
photographic depth or a hair-scattering claim."""
import argparse,json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,mat,write_sequence,sha
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_hdr_studio_study import world
from scene_registered_curve_reference import knot,authored,compare_stream,compare_shot

RATE=(25,1)


def fiber(j):
    v=(j-4)*.18
    return dict(knots=[
        knot([-1.50,-.63+v,.03*j],[1.12,1.0+v*.12,.19],.12-.008*(j%3),-.035),
        knot([-.14,.34+v*.70,.16+.045*j],[1.37,.11-.07*j,.10],.075-.006*(j%3),-.025),
        knot([1.49,.02+v*1.15,.35+.025*j],[1.24,-.83-v*.25,.18],.036+.004*(j%3),-.019)],
        seam_reference=[0.,0.,1.],axial_steps_per_segment=6,radial_sides=10)


def artwork(k,stock,out):
    w,h=240,136;plates=stock_frames(stock,w,h)[1:2];src=out/'art-photo'
    manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    # Actual four subpixel camera/receiver queries, not display antialiasing.
    # The independent explicit geometry comparison and every subpixel ray
    # count uses the same declared sample lattice; untouched photo uses the
    # union of physically influenced samples.
    a=authored(src,digest,out/'native-curve-art',w,h,first=0,rate=RATE,calibrated=False,grid=2,samples=1)
    a['curve_sources']=[dict(strands=[fiber(j) for j in range(i,9,3)]) for i in range(3)]
    pose=world(.18,-.08,4.0,8.,-19.,-8.,[1.,1.,1.])
    a['curve_nodes']=[dict(source=i,material=i,world=pose) for i in range(3)]
    a['scene']['materials']=[dict(mat(),albedo=[.78,.43,.13],metallic=.66,roughness=.34),
        dict(mat(),albedo=[.13,.58,.67],metallic=.52,roughness=.39),
        dict(mat(),albedo=[.83,.23,.07],metallic=.55,roughness=.42)]
    a['scene']['lights']=[dict(kind='directional',travel_direction=[.55,.24,1.],radiance=[3.7,3.1,2.3])]
    a['options']['ambient_irradiance']=[.38,.44,.54]
    a['options']['receiver']=dict(center=[0.,0.,6.5],normal=[0,0,-1],u_axis=[1,0,0],half_size=[7.,5.])
    geos=[];proofs=[]
    for s in a['curve_sources']:
        g,n,p=compare_stream(k,s);geos.append(g);proofs.append(p)
    art_dir=out/'art-reference';art_dir.mkdir()
    pics,metrics,replay,stats=compare_shot(k,a,plates,manifest,art_dir,RATE,geos,proofs)
    art=pics[0];plate=plates[0];delta=np.max(abs(art.astype(float)-plate),axis=-1)
    m=metrics[0];assert m['independent_foreground_samples']>500 and m['independent_receiver_blocked']>50
    assert (delta>.005).sum()>800
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    return plate,art,dict(physical=m,geometry=stats,independent_streams=proofs,timeline=replay,
        authored_strands=9,substantial_changed_pixels=int((delta>.005).sum()))


def panel(out,plate,art,m,controlled):
    canvas=Image.new('RGB',(1420,1040),'#13232d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#f0f4f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,21,'KIMO   /   NATIVE CUBIC STRAND GEOMETRY',24,'#78dfcc')
    text(42,65,'Real 3D curves, not cards or lines',44)
    text(42,122,'Tapered round swept surfaces, coherent frames, hard caps and genuine geometric occlusion.',23,'#aec6d2')
    pic(plate,42,168,650,369);pic(art,728,168,650,369)
    text(42,548,'Reviewed original aerial photograph',22)
    text(728,548,'Actual native opaque filament sculpture + shadows',22)
    text(42,624,f"{m['authored_strands']} authored curves / {m['geometry']['generated_triangles']:,} actual triangles",34,'#78dfcc')
    text(42,672,'Independent cubic sweep and rounded frame verification',22)
    text(42,726,f"{m['physical']['independent_foreground_samples']:,} / {m['physical']['independent_receiver_blocked']:,}",37,'#78dfcc')
    text(42,778,'Actual foreground / receiver shadow samples',21)
    text(728,624,f"{m['physical']['exact_outside_pixels']:,}",42,'#78dfcc')
    text(728,678,'Exterior original pixels bit-identical',22)
    text(728,725,f"{sum(q['inserted_off_camera_shadow_samples'] for q in controlled):,}",38,'#78dfcc')
    text(728,778,'Verified off-camera shadow samples in moving shot',21)
    text(42,900,'bellergy / CC0. Curves, camera, light and finite photograph receiver are authored, not measured scene geometry.',20,'#aec6d2')
    text(42,952,'Native FLOAT32 EXRs with 2x2 physical supersampling; display enlargement only. No hair transmission claim.',19)
    canvas.save(out/'native-curve-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(parents=True,exist_ok=False);source_sha=sha(stock)
    w,h=80,46;first=11;plates=stock_frames(stock,w,h);src=out/'reviewed-stock'
    manifest,digest=write_sequence(src,plates,first=first,rate=RATE)
    a=authored(src,digest,out/'native-stock-curves',w,h,first=first,rate=RATE,grid=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        g,n,p=compare_stream(k,a['curve_sources'][0])
        pictures,metrics,replay,stats=compare_shot(k,a,plates,manifest,out,RATE,[g],[p],offcamera=True)
        assert all(q['independent_foreground_samples']>0 and q['independent_receiver_blocked']>0 for q in metrics)
        plate,art,art_metrics=artwork(k,stock,out)
    assert sha(stock)==source_sha and sha(src/'manifest.json')==digest
    assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    panel(out,plate,art,art_metrics,metrics)
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,stock_oracle=metrics,timeline=replay,geometry=stats,independent_stream=p,artwork=art_metrics,
        provenance='explicit authored opaque strand geometry, camera, lights and finite receiver; no recovered photograph depth, hair scattering or global intersection claim.')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for k in ('exe','stock','out'):p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

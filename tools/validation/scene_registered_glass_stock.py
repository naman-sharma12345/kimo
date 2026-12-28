#!/usr/bin/env python3
"""Real licensed aerial video projected onto an explicit finite radiance
screen and physically refracted by actual closed convex native glass.
No photographic depth is estimated; the screen is artist authored."""
import argparse
import json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont

from scene_registered_composite_stock import display
from scene_registered_glass_reference import authored,verify_oracle,local_rays,camera_matrix,ANGLES,BOX,SIZE,C,FIRST
from scene_registered_probe_reference import probe_file
from scene_registered_sequence_reference import Kimo,read,fname,sha,verify_package,write_sequence
from scene_registered_sequence_stock import stock_frames


def escape_dome():
    # Authored finite HDR radiance cells. Deliberate light blue sky tones
    # plus restrained, differently colored bright reflection cells.
    y,x=np.mgrid[:8,:16]
    d=np.stack([.14+.045*y,.24+.038*y,.38+.038*y],-1)
    d=np.broadcast_to(d,(8,16,3)).copy()
    d[1:3,6:10]=[1.7,2.1,2.8]
    d[3:5,2:4]=[.8,.68,.49]
    return d.astype('f4')


def occupancy(a,frame):
    d,_=local_rays(a);d=d@camera_matrix(ANGLES).T
    eye=np.array([-.125+.25*(frame-100)/4.,0,0])
    center=BOX+[-.125+.25*(frame-100)/4.,0,0]
    lo=center-SIZE/2;hi=center+SIZE/2
    with np.errstate(divide='ignore',invalid='ignore'):
        t1=(lo-eye)/d;t2=(hi-eye)/d
        near=np.min(np.stack([t1,t2]),axis=0).max(axis=-1)
        far=np.max(np.stack([t1,t2]),axis=0).min(axis=-1)
    mask=(near<=far)&(near>=.1)
    return mask.sum(axis=(2,3))


def panel(out,plate,art,records,receipt):
    canvas=Image.new('RGB',(1400,940),'#14232d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#eef5f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,20,'KIMO   /   PHOTOGRAPHIC OPTICS',24,'#78e1cc')
    text(42,63,'The real photograph, through actual glass',44)
    text(42,121,'Certified 3D refraction, Fresnel reflections and RGB absorption. No screen-space warp of the exterior.',22,'#afc5d1')
    pic(plate,42,171,642,361);pic(art,716,171,642,361)
    text(42,545,'Reviewed original licensed aerial stock',23)
    text(716,545,'Native optical transport on the original raster',23)
    text(42,622,f"{receipt['exact_exterior_original_pixels']:,}",43,'#78e1cc')
    text(42,677,'Exterior original pixels preserved bit-for-bit',22)
    text(42,730,f"{receipt['native_stats']['total_internal_reflections']:,}",41,'#78e1cc')
    text(42,783,'Actual internally reflected optical segments',22)
    text(716,622,f"{receipt['native_stats']['max_photo_displacement_px']:.1f} px",40,'#78e1cc')
    text(716,677,'Largest actual calibrated photo-ray relocation',21)
    mx=max(r['max_abs'] for r in records)
    text(716,730,f"{mx:.2g}",41,'#78e1cc')
    text(716,783,'Independent 3-frame stock oracle max RGB error',21)
    text(42,854,'bellergy / CC0. Photo projection plane and glass geometry are authored, not inferred from the footage.',21,'#afc5d1')
    text(42,893,'Native lossless FLOAT32 EXRs; display conversion/enlargement only.',20)
    canvas.save(out/'native-photographic-glass-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);source_hash=sha(stock)
    values=escape_dome();rot=-11.;probe=probe_file(out/'reviewed-art-dome.exr',values,4,rot)
    w,h=120,68;plates=stock_frames(stock,w,h)
    src=out/'stock-original';manifest,digest=write_sequence(src,plates,first=FIRST,rate=(25,1))
    a=authored(src,digest,out/'stock-glass',w,h,probe,grid=2,samples=1,rate=(25,1))
    a['glass']['absorption_per_scene_unit']=[.2,.37,.62]
    a['glass']['max_absolute_error']=1e-5
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);pics,replay=verify_package(k,r,out/'stock-glass',plates,manifest,first=FIRST,rate=(25,1))
        records=verify_oracle(a,pics,plates,r,values,rot)
        # Larger actual artistic image. Same physical optical profile,
        # additional grid samples, no fake enlargement in native proof.
        aw,ah=240,135;original=stock_frames(stock,aw,ah)[1:2]
        art_src=out/'art-original';art_m,art_digest=write_sequence(art_src,original,first=FIRST,rate=(25,1))
        aa=authored(art_src,art_digest,out/'art-glass',aw,ah,probe,grid=2,samples=1,rate=(25,1))
        aa['glass']['absorption_per_scene_unit']=[.18,.34,.61]
        aa['glass']['max_absolute_error']=1e-5
        ar=k.call(C,**aa)
        art_p,art_replay=verify_package(k,ar,out/'art-glass',original,art_m,first=FIRST,rate=(25,1))
    cover=occupancy(aa,FIRST)
    stats=ar['frame_stats'][0]['stats']
    assert int(cover.sum())==stats['glass_primary_hits']
    outside=cover==0
    np.testing.assert_array_equal(art_p[0][outside].view('u4'),original[0][outside].view('u4'))
    assert stats['photo_screen_hits']>0 and stats['total_internal_reflections']>0
    assert stats['max_photo_displacement_px']>1.
    art=dict(exact_exterior_original_pixels=int(outside.sum()),independently_covered_samples=int(cover.sum()),
        native_stats=stats,timeline=art_replay)
    assert sha(stock)==source_hash
    assert all(sha(src/row['file'])==row['sha256'] for row in manifest['frames'])
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_hash,photo_projection_provenance='explicit artist-authored plane; no measured/reconstructed depth',
        timeline=replay,stock_oracle=records,art=art)
    panel(out,original[0],art_p[0],records,art)
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for k in ('exe','stock','out'):p.add_argument('--'+k,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""Actual native displacement and independent geometry witnesses over licensed
real photographs. Artwork is authored relief geometry, not recovered plate depth."""
import argparse,copy,json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,mat,write_sequence,read,fname,sha
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_hdr_studio_study import world
from scene_registered_displacement_reference import C,ORDINARY,FIRST,RATE,VALUES,authored,compare,write_map,strip,explicit,coverage


def art_height():
    # Original authored abstract sculptural relief: broad curved ridge,
    # nested circular scallops and a tapered surrounding groove.
    y,x=np.mgrid[:65,:97];u=x/96*2-1;v=y/64*2-1
    r=np.sqrt((u*.94)**2+(v*1.12)**2);angle=np.arctan2(v,u)
    envelope=np.maximum(0.,1-np.maximum(abs(u),abs(v))**5)
    rings=.5+.5*np.cos(25*r+2.2*np.sin(3*angle))
    center=.5+.5*np.cos(11*(u+.40*np.sin(3.6*v))+3*v)
    groove=np.exp(-((r-.70-.035*np.cos(6*angle))/.085)**2)
    height=.43+envelope*(.18*rings+.17*center+.22*groove)
    return np.rint(65535*np.clip(height,0,1)).astype('u2')


def artwork(exe,stock,out):
    w,h=280,158;plates=stock_frames(stock,w,h)[1:2]
    src=out/'art-plate';manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    values=art_height();entry=write_map(out/'art-authored-height.tiff',values)
    bounds=(-1.50,1.50,-.875,.875);cells=4;n=8
    a=authored(src,digest,out/'native-geometric-art',entry,w,h,values,bounds,cells,n,amplitude=.42,midlevel=.30,grid_samples=1,calibrated=False)
    a['scene']['nodes']=[dict(source=0,material=0,world=world(.45,-.12,3.9,9.,-26.,-8.,[1.,1.,1.]))]
    a['scene']['materials']=[dict(mat(),albedo=[.78,.46,.12],metallic=.61,roughness=.37,double_sided=True)]
    a['scene']['lights']=[dict(kind='directional',travel_direction=[.56,.24,1.],radiance=[3.8,3.1,2.3])]
    a['options']['ambient_irradiance']=[.36,.40,.48]
    a['options']['receiver']=dict(center=[0.,0.,6.2],normal=[0,0,-1],u_axis=[1,0,0],half_size=[7.,5.])
    # Independently authored geometry, actual native render with reviewed
    # map and flat source control. Never paint the difference afterwards.
    art_dir=out/'art-reference';art_dir.mkdir()
    with Kimo(exe=str(exe),timeout=300.) as k:
        pics,metrics,replay,stats,geo,cov,flat=compare(k,a,values,plates,manifest,art_dir,bounds=bounds,cells=cells)
        q=strip(a,a['scene']['sources'][0],out/'flat-native-art');k.call(ORDINARY,**q)
    flatpic=read(out/'flat-native-art'/fname(0),0,RATE);art=pics[0];plate=plates[0]
    d=np.max(abs(art.astype(float)-flatpic.astype(float)),axis=-1)
    assert (d>.01).sum()>300
    np.testing.assert_array_equal(art[~cov['mask']].view('u4'),plate[~cov['mask']].view('u4'))
    receipt=dict(physical=metrics[0],geometry=stats,timeline=replay,map_sha256=entry['sha256'],substantial_displacement_change_pixels=int((d>.01).sum()))
    return plate,flatpic,art,values,receipt


def panel(out,plate,control,art,values,metrics):
    canvas=Image.new('RGB',(1420,1060),'#13232e');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#f0f4f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,21,'KIMO   /   GEOMETRIC DISPLACEMENT',24,'#78dfcc')
    text(42,65,'Detail that changes real geometry',44)
    text(42,122,'An authored height texture displaces native triangles, not just shading normals or a 2D layer.',23,'#aec6d2')
    pic(control,42,168,650,367);pic(art,728,168,650,367)
    text(42,548,'Native flat source + geometric shadow control',22)
    text(728,548,'Native displaced relief + actual geometric shadows',22)
    # Original input photo and authored scalar map are separate provenance.
    pic(plate,42,611,408,230)
    v=Image.fromarray(np.rint(values.astype(float)*255/65535).astype('u1')).convert('RGB')
    canvas.paste(v.resize((345,230),Image.Resampling.NEAREST),(476,611))
    text(42,854,'Reviewed original aerial stock',20)
    text(476,854,'Explicit authored uncolored height map',19)
    phys=metrics['physical'];geo=metrics['geometry']['sources'][0]
    text(870,609,f"{geo['diced_triangles']:,}",42,'#78dfcc');text(870,664,'Actual diced triangles',21)
    text(870,710,f"{phys['independently_changed_silhouette_samples']:,} / {phys['independently_changed_receiver_shadow_samples']:,}",37,'#78dfcc')
    text(870,753,'Changed silhouette / shadow samples',19)
    text(870,790,f"{phys['exterior_pixels']:,}",36,'#78dfcc')
    text(870,833,'Exterior original pixels bit-identical',19)
    text(42,940,'bellergy / CC0. Sculpture, height map, lights, camera and photo receiver are authored, not measured scene depth.',20,'#aec6d2')
    text(42,983,'Native FLOAT32 EXRs; display conversion/enlargement only. Finite actual triangles; no adaptive pixel-error claim.',19)
    canvas.save(out/'native-geometric-displacement-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);source_sha=sha(stock)
    w,h=80,46;plates=stock_frames(stock,w,h);src=out/'reviewed-stock';manifest,digest=write_sequence(src,plates,first=FIRST,rate=RATE)
    entry=write_map(out/'reviewed-height.tiff',VALUES)
    a=authored(src,digest,out/'native-stock-displacement',entry,w,h,grid_samples=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        pics,metrics,replay,stats,geo,cov,flat=compare(k,a,VALUES,plates,manifest,out)
    plate,control,art,values,art_metrics=artwork(exe,stock,out)
    assert sha(stock)==source_sha and sha(Path(entry['source_path']))==entry['sha256']
    assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    panel(out,plate,control,art,values,art_metrics)
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,stock_oracle=metrics,timeline=replay,geometry=stats,artwork=art_metrics,
        provenance='explicit geometry, scalar texture, camera and finite photograph receiver authored; no inferred sea depth or lighting.')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for name in ('exe','stock','out'):p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""Actual native dynamic cloth silhouette and geometric casts on licensed
real photographs. Authored cloth, constraints, environment and camera;
nothing here infers the real photograph's weather or geometry."""
import argparse,copy,json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,mat,write_sequence,read,fname,sha
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_hdr_studio_study import world
from scene_registered_cloth_reference import C,ORDINARY,source,config,solve,scene_for,authored,compare_shot,compare_cache,expected_stream,ticks_for,coverage

RATE=(25,1)


def artwork(k,stock,out):
    w,h=240,136;plates=stock_frames(stock,w,h)[1:2];src=out/'art-photo'
    manifest,digest=write_sequence(src,plates,first=8,rate=RATE)
    nx,ny=8,5;geo=source(nx,ny,(-1.25,1.25,-.625,.625))
    cfg=config(geo,nx,start=0,steps=8);cfg['surface_density']=.55
    cfg['wind_velocity']=[.5,0.,9.];cfg['velocity_damping_per_second']=1.
    cfg['bend_compliance']=.006;cfg['plane']['offset']=-.625
    # Hold one vertical hem at a static authored rig position, not a
    # hidden photograph track; the opposite edge is entirely dynamic.
    cfg['pins']=[dict(vertex=j*(nx+1),keys=[dict(tick=0,position=geo['stream']['vertices'][j*(nx+1)]['position'])]) for j in range(ny+1)]
    scene=scene_for(geo,world(.4,-.05,4.1,8.,-32.,-10.,[1.,1.,1.]))
    scene['materials']=[dict(mat(),albedo=[.07,.40,.49],metallic=.10,roughness=.42,double_sided=True)]
    scene['lights'][0]['radiance']=[3.1,2.7,2.]
    a=authored(src,digest,out/'native-cloth-art',w,h,scene,cfg,rate=RATE,samples=1,grid=1,calibrated=False)
    ind=solve(geo,cfg,RATE,[0,64]);truth,stats=ind
    cache,cache_metrics=compare_cache(k,scene,cfg,RATE,[0,64],ind)
    art_dir=out/'art-reference';art_dir.mkdir()
    pics,metrics,replay,receipt=compare_shot(k,a,plates,manifest,art_dir,RATE,truth,cache)
    q=copy.deepcopy(a);q.pop('cloth');q['scene']['sources'][0]=expected_stream(geo,truth[0]['positions'])
    q['output_dir']=str(out/'native-rest-art');k.call(ORDINARY,**q)
    rest=read(Path(q['output_dir'])/fname(8),8,RATE)
    before=coverage(q,q['scene']['sources'][0],w,h)
    after=coverage(a,expected_stream(geo,truth[64]['positions']),w,h)
    silhouette=int(np.count_nonzero(before['fg']!=after['fg']))
    shadows=int(np.count_nonzero(before['blocks']!=after['blocks']))
    art=pics[0];plate=plates[0];delta=np.max(abs(art.astype(float)-rest),axis=-1)
    changed=int((delta>.005).sum())
    assert silhouette>0 and shadows>0 and changed>300 and stats['plane_projections']>0,(silhouette,shadows,changed,stats)
    np.testing.assert_array_equal(art[~after['mask']].view('u4'),plate[~after['mask']].view('u4'))
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    return plate,rest,art,dict(physical=metrics[0],cache=cache_metrics,simulation=receipt,timeline=replay,
        actual_mesh_triangles=len(geo['stream']['indices']),actual_pinned_vertices=len(cfg['pins']),
        changed_silhouette_samples=silhouette,changed_receiver_shadow_samples=shadows,substantial_dynamic_change_pixels=changed,
        authored_art_cloth_config=cfg)


def panel(out,plate,rest,art,metrics,controlled):
    canvas=Image.new('RGB',(1420,1060),'#14242d');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=23,c='#f0f4f7'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,21,'KIMO   /   SIMULATED CLOTH GEOMETRY',24,'#78dfcc')
    text(42,65,'Fabric that actually moves in 3D',44)
    text(42,122,'Authored wind, gravity, pinned hem and physical fabric constraints drive actual triangles.',23,'#aec6d2')
    pic(rest,42,168,650,369);pic(art,728,168,650,369)
    text(42,548,'Rest cloth + geometric shadow control',22)
    text(728,548,'Native simulated cloth + changed geometric shadow',22)
    pic(plate,42,620,421,239)
    text(42,871,'Reviewed original aerial photograph',20)
    st=metrics['cache']['independent'];phys=metrics['physical']
    text(500,617,f"{metrics['actual_mesh_triangles']:,} triangles  /  {metrics['actual_pinned_vertices']} pinned vertices",30,'#78dfcc')
    text(500,665,f"{st['plane_projections']:,} exact discrete plane contact projections",26)
    text(500,708,f"{metrics['changed_silhouette_samples']:,}  /  {metrics['changed_receiver_shadow_samples']:,}",39,'#78dfcc')
    text(500,756,'Independently changed silhouette / receiver shadow samples',21)
    text(500,794,f"{phys['exact_outside_pixels']:,}",38,'#78dfcc')
    text(500,840,'Exterior original pixels bit-identical',21)
    text(42,940,'bellergy / CC0. Cloth rig, weather, light, camera and finite receiver authored, not inferred from the photograph.',20,'#aec6d2')
    text(42,983,'Actual native FLOAT32 EXRs; display conversion/enlargement only. No garment-body or self-collision claim.',19)
    canvas.save(out/'native-cloth-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);source_sha=sha(stock)
    w,h=80,46;first=11;plates=stock_frames(stock,w,h);src=out/'reviewed-stock'
    manifest,digest=write_sequence(src,plates,first=first,rate=RATE)
    geo=source();cfg=config(geo,start=10,steps=8);scene=scene_for(geo)
    a=authored(src,digest,out/'native-stock-cloth',w,h,scene,cfg,rate=RATE,samples=2,grid=1)
    ticks=sorted({tick for f in range(first,first+len(plates)) for tick in ticks_for(a,f)})
    ind=solve(geo,cfg,RATE,ticks)
    with Kimo(exe=str(exe),timeout=300.) as k:
        cache,cache_metrics=compare_cache(k,scene,cfg,RATE,ticks,ind)
        pics,metrics,replay,receipt=compare_shot(k,a,plates,manifest,out,RATE,ind[0],cache)
        assert all(r['independent_foreground_subsamples']>0 and r['independent_blocked_receiver_rays']>0 for r in metrics)
        assert len({q['stream_sha256'] for q in receipt['simulation']['samples']})==len(ticks)
        plate,rest,art,art_metrics=artwork(k,stock,out)
    assert sha(stock)==source_sha and sha(src/'manifest.json')==digest
    assert all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    panel(out,plate,rest,art,art_metrics,metrics)
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        reviewed_derivative_sha256=source_sha,stock_oracle=metrics,timeline=replay,simulation=receipt,cache=cache_metrics,artwork=art_metrics,
        provenance='explicit authored cloth, weather, rigid rig, camera and finite photograph receiver; no inferred photo geometry/weather.')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for name in ('exe','stock','out'):p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

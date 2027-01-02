#!/usr/bin/env python3
"""Actual native registered RGB multiple-scattering stock proof. Same
density, extinction, emission and known boundary lights; a native
zero-scattering control isolates physically computed in-scattering."""
import argparse,copy,json
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from scene_registered_sequence_reference import Kimo,write_sequence,sha
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
from scene_registered_multiscatter_reference import authored,volume,small,compare_shot

RATE=(25,1)


def plume():
    # Explicit authored volumetric shapes and incidence, not captured depth.
    # Smooth Gaussian lobe densities with taper to vacuum; no outside grid
    # clipping or post-render image filter. Two emission cores yield colored
    # multiple scattering in surrounding non-emissive cells.
    nx,ny,nz=16,14,12
    z,y,x=np.indices((nz,ny,nx),dtype=float)
    X=(x+.5)/nx*2-1;Y=(y+.5)/ny*2-1;Z=(z+.5)/nz*2-1
    a=np.exp(-((X+.32)/.46)**2-((Y-.13+.12*np.sin(3*Z))/.38)**2-((Z+.08)/.6)**2)
    b=np.exp(-((X-.31)/.42)**2-((Y+.12+.08*np.cos(4*X))/.43)**2-((Z-.19)/.52)**2)
    w=np.exp(-((X+.04)/.7)**2-((Y+.48-.18*np.sin(4*X))/.22)**2-((Z+.18)/.48)**2)
    shape=(1.08*a+.91*b+.46*w)
    edge=np.maximum(0.,1.-X**8)*np.maximum(0.,1.-Y**8)*np.maximum(0.,1.-Z**8)
    rho=np.maximum(0.,shape*edge-.055)*1.5;rho=rho.astype('f4')
    emit=np.zeros(rho.shape+(3,))
    hot=np.exp(-((X+.40)/.19)**2-((Y-.18)/.23)**2-((Z+.08)/.24)**2)
    cold=np.exp(-((X-.33)/.19)**2-((Y+.14)/.22)**2-((Z-.17)/.26)**2)
    hot=np.where(hot>.08,hot,0.);cold=np.where(cold>.08,cold,0.)
    emit[:]=hot[...,None]*np.array([2.9,.52,.055])+cold[...,None]*np.array([.05,.52,2.6])
    emit[rho==0]=0.
    return volume([-1.65,-.79,2.65],[1.58,.77,4.42],[nx,ny,nz],rho,[.83,.72,.60],[.77,.76,.80],emit,
        [[.9,.29,.065],[.07,.23,1.2],[.04,.08,.20],[.065,.04,.035],[.01,.012,.017],[.04,.04,.04]],
        dirs=24,it=96,tol=1e-9)


def artwork(k,stock,out):
    w,h=240,136;plates=stock_frames(stock,w,h)[1:2];src=out/'art-photo'
    manifest,digest=write_sequence(src,plates,first=0,rate=RATE)
    v=plume()
    a=authored(src,digest,out/'native-multiscattering-plume',w,h,v,first=0,rate=RATE,grid=2,calibrated=False,moving=False)
    pic,metrics,replay,sol=compare_shot(k,a,plates,manifest,RATE)
    control=copy.deepcopy(a);control['output_dir']=str(out/'native-absorption-emission-plume')
    control['volume']['scattering_albedo_rgb']=[0.]*3
    cp,cm,ct,cs=compare_shot(k,control,plates,manifest,RATE)
    delta=np.max(pic[0].astype(float)-cp[0].astype(float),axis=-1)
    # Native full and absorption/emission control differ only in scatter
    # coefficients. Native output must not be darker in any channel.
    assert np.min(pic[0].astype(float)-cp[0].astype(float))>=-1e-7
    assert (delta>.01).sum()>100 and delta.max()>.025
    assert metrics[0]['higher_than_independent_single_scatter_pixels']>100
    assert sol['higher_order_mean_max']>.001
    assert sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    receipt=dict(multiple_scattering=metrics[0],timeline=replay,solver=sol,
        absorption_emission_control=cm[0],control_timeline=ct,control_solver=cs,
        native_scattering_pixels_above_0p01=int((delta>.01).sum()),native_scattering_max_channel=float(delta.max()),
        authored_nonemissive_occupied_cells=int(np.sum((np.array(v['density'])>0)&(np.max(v['emission_per_density_unit'],axis=1)==0))))
    assert receipt['authored_nonemissive_occupied_cells']>100
    return plates[0],cp[0],pic[0],receipt


def panel(out,original,control,full,r):
    canvas=Image.new('RGB',(1440,1060),'#14242f');d=ImageDraw.Draw(canvas)
    def text(x,y,s,n=24,c='#eaf4f9'):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    text(42,25,'KIMO / NATIVE VOLUMETRIC MULTIPLE SCATTERING',23,'#75dcca')
    text(42,69,'Light travels through the fog, then scatters again',41)
    text(42,126,'Identical authored voxel density, extinction and emission; only scattering changes.',23,'#b5cad5')
    pic(control,42,170,662,375);pic(full,736,170,662,375)
    text(42,558,'Native absorption + emission control (no scattering)',21)
    text(736,558,'Native repeated RGB scattering',21)
    pic(original,42,622,423,240);text(42,874,'Original reviewed photograph',20)
    text(510,620,f"{r['native_scattering_pixels_above_0p01']:,} pixels",36,'#75dcca')
    text(510,665,'receive >0.01 additional actual native scattered radiance',21)
    text(510,712,f"{r['multiple_scattering']['higher_than_independent_single_scatter_pixels']:,} pixels",36,'#75dcca')
    text(510,757,'exceed the independently evaluated single-scatter reconstruction',21)
    text(510,806,f"{r['multiple_scattering']['independent']['exact_outside_pixels']:,} exterior pixels preserved exactly",24)
    text(42,955,'bellergy / CC0. Explicitly authored density, emission, colored incoming boundary and camera; not inferred photo depth/light.',18,'#b5cad5')
    text(42,997,'Actual native FLOAT32 EXRs, 2x2 spatial samples. Discrete 24-direction positive finite-volume solve; no continuum error claim.',18)
    canvas.save(out/'native-multiscatter-stock-panel.png')


def run(exe,stock,out):
    out.mkdir(parents=True,exist_ok=False);stockhash=sha(stock)
    w,h=80,46;first=11;plates=stock_frames(stock,w,h);src=out/'reviewed-moving-stock'
    manifest,digest=write_sequence(src,plates,first=first,rate=RATE)
    a=authored(src,digest,out/'native-stock-multiscatter',w,h,small(),first=first,rate=RATE,grid=2)
    with Kimo(exe=str(exe),timeout=300.) as k:
        pics,metrics,replay,sol=compare_shot(k,a,plates,manifest,RATE)
        assert all(q['higher_than_independent_single_scatter_pixels']>0 for q in metrics)
        original,control,full,art=artwork(k,stock,out)
    assert sha(stock)==stockhash and sha(src/'manifest.json')==digest and all(sha(src/r['file'])==r['sha256'] for r in manifest['frames'])
    panel(out,original,control,full,art)
    report=dict(binary_sha256=sha(exe),sdk=OpenEXR.__version__,source='bellergy / CC0 1.0',
        source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',reviewed_derivative_sha256=stockhash,
        stock_oracle=metrics,stock_solver=sol,timeline=replay,artwork=art,
        provenance='Actual native discrete multiple scattering in explicit stationary RGB voxel density, authored finite source emission and known incoming boundary radiance; untouched opaque photograph is separate known camera terminal; no inferred captured lighting or depth.')
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))


if __name__=='__main__':
    p=argparse.ArgumentParser()
    for name in ('exe','stock','out'):p.add_argument('--'+name,type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

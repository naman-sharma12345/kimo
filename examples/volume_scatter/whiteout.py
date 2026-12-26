"""WHITEOUT — a moving-camera CC0 tunnel plate with native depth-terminated scattering.
Neither the depth map nor the emitter path is measured or learned 3-D geometry:
these are screen-space authored controls aligned approximately with vanishing point.
"""
import argparse,json,sys,math,hashlib
from pathlib import Path
import numpy as np
from PIL import Image
ROOT=Path(__file__).resolve().parent
sys.path.insert(0,str(ROOT.parent))
from mcp_client import Kimo

# Approximate hand-authored vanishing-point observations from the real clip.
# t seconds, x/y normalized full frame. Not measured camera tracking.
VP=[(0,.46,.21),(.5,.51,.215),(1,.66,.16),(1.5,.73,.15),
    (2,.64,.16),(2.5,.58,.16),(3,.50,.22),(3.5,.52,.245),
    (4,.44,.27),(4.5,.40,.24),(5,.48,.24),(5.5,.50,.22)]
Z=[(0,14),(.5,13),(1,11),(1.5,9.8),(2,9.3),(2.5,8.6),
   (3,7.4),(3.5,6.3),(4,4.6),(4.5,3.5),(5,3.0),(5.5,2.5)]
FOV=58.;ZN=0.9;ZF=22.;VX=.5;VY=.2
def prop(pairs):
    return {'base':pairs[0][1],'keys':[{'t':v[0],'v':v[1],'ease':'linear'} for v in pairs]}
def smooth(pairs):
    return {'base':pairs[0][1],'keys':[{'t':v[0],'v':v[1],'ease':'in_out'} for v in pairs]}
def node(i,t,p=None,**inputs):
    n={'id':i,'type':t}
    if p is not None:n['params']=p
    if inputs:n['inputs']=inputs
    return n
def build(folder,mcp,w,h,fps,secs,stock):
    folder.mkdir(parents=True,exist_ok=True)
    # Approximate tunnel cross-section: cylinder radius 2.4 camera units,
    # camera inside the volume, plane floor 1.25 units below its horizon.
    # This is an authored depth proxy, not a reconstructed/certified map.
    yy,xx=np.mgrid[:h,:w].astype(np.float32)
    tan=math.tan(math.radians(FOV)/2)
    sx=((xx+.5)/w - VX)*2*tan*w/h
    sy=((yy+.5)/h - VY)*2*tan
    r=np.sqrt(sx*sx+sy*sy)
    zwall=2.4/np.maximum(r,.001)
    zfloor=np.where(sy>0,1.25/np.maximum(sy,.001),1e4)
    z=np.clip(np.minimum(zwall,zfloor),ZN,ZF)
    u=np.rint((z-ZN)/(ZF-ZN)*255).astype(np.uint8)
    Image.fromarray(np.dstack([u,u,u])).save(folder/'authored_tunnel_depth.png')
    # Optional density plate has original gentle particulate inhomogeneity;
    # no graded or composited footage or painted flare is stored here.
    rng=np.random.default_rng(321)
    noise=Image.fromarray(np.rint(rng.random((18,32))*255).astype(np.uint8)).resize((w,h),Image.Resampling.BICUBIC)
    d=np.rint(115+0.53*np.asarray(noise,dtype=np.float32)).astype(np.uint8)
    Image.fromarray(np.dstack([d,d,d])).save(folder/'authored_density.png')
    with Kimo(str(mcp),timeout=600) as k:
        c=lambda tool,**a:k.call(tool,observe='off',**a)
        c('project_set',width=w,height=h,fps=fps)
        def plate(name,path):
            track=c('add_track',name=name)['track_id']
            asset=c('import_media',path=str(path))['asset_id']
            return c('add_clip',track_id=track,source_type='media',asset_id=asset,start=0,duration=secs,fit='stretch')['clip_id']
        ids={'picture':plate('CC0 real moving camera • tiburi',stock),'tunnelZ':plate('Authored depth proxy',folder/'authored_tunnel_depth.png'),
             'density_data':plate('Authored density control',folder/'authored_density.png')}
        owner=c('add_clip',track_id=c('add_track',name='WHITEOUT • native camera-ray medium')['track_id'],source_type='solid',color=[0,0,0],start=0,duration=secs)['clip_id']
        zs=prop(Z)
        pos=[prop([(t,(2*x-1)*tan*w/h*z) for (t,x,y),(_,z) in zip(VP,Z)]),
             prop([(t,(1-2*y)*tan*z) for (t,x,y),(_,z) in zip(VP,Z)]),zs]
        x=prop([(t,a) for t,a,b in VP]);y=prop([(t,b) for t,a,b in VP])
        lamp_strength=smooth([(0,0),(.55,.03),(1.1,.48),(1.58,1.45),(2.2,1.85),(2.8,2.75),(3.1,2.2),(3.55,3.2),(4.25,4.4),(4.7,7.8),(5.05,2.0),(5.5,.07)])
        params={'channel':'red','near':'dark','depth_units':'normalized','z_near':ZN,'z_far':ZF,'fov_y':FOV,
                'density':smooth([(0,.014),(.8,.028),(2,.050),(3.6,.078),(4.65,.089),(5.5,.045)]),
                'height_falloff':.14,'fog_color':[.022,.036,.052],
                'light':{'position':pos,'color':[.63,.83,1.],'intensity':lamp_strength,
                         'radius':.52,'range':3.6,'anisotropy':.22,'samples':20}}
        lightz=prop([(t,(z-ZN)/(ZF-ZN)) for t,z in Z])
        # Native shape emitter core is very small; most luminance from the
        # visible atmospheric rays, not a gradient superimposed in software.
        rad=smooth([(0,.0001),(.8,.001),(1.2,.0024),(2,.004),(3,.008),(4,.014),(4.6,.024),(5.1,.014),(5.5,.0005)])
        fade=smooth([(0,0),(.8,.15),(1.3,.45),(2.2,.8),(3.8,.88),(4.7,1),(5.5,.06)])
        graph={'nodes':[node(i,'input') for i in ids]+[
            node('z_registered','affine',{'x':prop([(t,(a-VX)*w) for t,a,b in VP]),'y':prop([(t,(b-VY)*h) for t,a,b in VP]),'edge':'clamp'},source='tunnelZ'),
            node('d_drift','affine',{'x':prop([(0,0),(secs,-.018*w)]),'edge':'repeat'},source='density_data'),
            node('base','grade',{'exposure':-.38,'contrast':1.07,'saturation':.69,'gain_rgb':[.94,1.01,1.06]},source='picture'),
            node('air','volume_scatter',params,source='base',depth='z_registered',density='d_drift'),
            node('core','shape',{'shape':'circle','cx':x,'cy':y,'radius':rad,'feather':.003,'color':[.82,.94,1.]}),
            node('hot','grade',{'exposure':2.3},source='core'),
            node('visible_core','affine',{'opacity':fade},source='hot'),
            node('coreZ','solid',{'color':[lightz,lightz,lightz,1]}),
            node('occluded','depth_merge',{'near':'dark','softness':.02},a='air',b='visible_core',depth_a='z_registered',depth_b='coreZ'),
            node('finish','bloom',{'threshold':.67,'knee':.14,'intensity':.44,'scatter':.77,'levels':6},source='occluded')], 'output':'finish'}
        c('add_vfx_graph',clip_id=owner,graph=graph,clip_inputs=ids,hide_inputs=True,fade=0)
        c('save_project',path=str(folder/'Whiteout.kimo'))
        (folder/'graph.json').write_text(json.dumps({'owner':owner,'bindings':ids,'graph':graph},indent=2))
def render(folder,mcp,secs,times,video):
    f=json.loads((folder/'graph.json').read_text())
    g=f['graph']; owner=f['owner'];ids=f['bindings']
    with Kimo(str(mcp),timeout=1200) as k:
        k.call('load_project',path=str(folder/'Whiteout.kimo'))
        original=json.loads((folder/'Whiteout.kimo').read_text());effect=next(e for tr in original['tracks'] for clip in tr['clips'] if clip['id']==owner for e in clip['effects'] if e['kind']=='vfx_graph')
        for t in times:
            print('native still',t,flush=True)
            k.call('render_frame',time=t,path=str(folder/('Whiteout-%0.3fs.png'%t)))
        if times:
            # Matched counterfactuals: same footage, grade, core, lens, timing.
            # Only volume_scatter is disabled so the comparison isolates it.
            t=times[-1]
            alt=json.loads(json.dumps(g))
            fog=next(n for n in alt['nodes'] if n['id']=='air')
            fog['params']['density']=0
            k.call('add_vfx_graph',clip_id=owner,effect_id=effect['id'],graph=alt,clip_inputs=ids,hide_inputs=True,fade=0,observe='off')
            k.call('render_frame',time=t,path=str(folder/'Whiteout-no-medium.png'))
            # Native transmittance is a raw diagnostic, not cosmetically graded.
            diag=json.loads(json.dumps(g))
            next(n for n in diag['nodes'] if n['id']=='air')['params']['output']='transmittance'
            diag['output']='air'
            k.call('add_vfx_graph',clip_id=owner,effect_id=effect['id'],graph=diag,clip_inputs=ids,hide_inputs=True,fade=0,observe='off')
            k.call('render_frame',time=t,path=str(folder/'Whiteout-transmittance.png'))
            k.call('load_project',path=str(folder/'Whiteout.kimo'))
        if video:
            print(k.call('export',path=str(folder/'Whiteout.mp4'),start=0,end=secs,audio=False,crf=18,timeout=3600),flush=True)
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--mcp',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    p.add_argument('--stock',type=Path,required=True);p.add_argument('--width',type=int,default=960);p.add_argument('--height',type=int,default=540)
    p.add_argument('--fps',type=int,default=24);p.add_argument('--seconds',type=float,default=5.5);p.add_argument('--still',type=float,nargs='*',default=[3.8]);p.add_argument('--video',action='store_true');p.add_argument('--resume',action='store_true')
    a=p.parse_args(); f=a.out.resolve();m=a.mcp.resolve()
    if not a.resume:
        with a.stock.open('rb') as data:
            if hashlib.file_digest(data,'sha1').hexdigest()!='fbbb09520d2a2dd645371756030ad30b75cb55e6':
                p.error('stock differs from the reviewed CC0 source; these hand-authored depth and camera keys are specific to that clip')
        build(f,m,a.width,a.height,a.fps,a.seconds,a.stock.resolve())
    render(f,m,a.seconds,a.still,a.video)

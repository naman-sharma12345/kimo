"""An original miniature for Kimo's depth_merge node. No composite is baked into the plates.
Usage: python orbital.py --out /tmp/orbital --cli /path/to/kimo
Requires numpy, Pillow, a built Kimo CLI, and FFmpeg for the Kimo export.
"""
import argparse
import json
import math
import sys
from pathlib import Path
import subprocess
import numpy as np
from PIL import Image

def plates(folder, w, h):
    rng = np.random.default_rng(416)
    y, x = np.mgrid[:h,:w].astype(np.float32)
    x=(x+.5-w*.52)/(h*.295); y=(y+.5-h*.49)/(h*.295)
    def rgb(*v): return np.stack(np.broadcast_arrays(*v), axis=-1)
    def save(name, color, alpha=None):
        if alpha is not None: color=np.dstack((color,alpha))
        Image.fromarray(np.rint(np.clip(color,0,1)*255).astype('uint8')).save(folder/(name+'.png'))
    def cloud(x, y, seed):
        # Periodic band-limited Fourier basis. Independent spectral bands
        # break up both large atmospheric contours and their finer marbling.
        rr=np.random.default_rng(seed); f=np.zeros_like(x)
        for k in range(1,7):
            a=rr.uniform(0,2*np.pi); ph=rr.uniform(0,2*np.pi)
            f+=np.cos((x*np.cos(a)+y*np.sin(a))*2**k+ph)/(1.65**k)
        return f
    # Sky, without either hero surface.
    haze=np.exp(-((x+1.55)*.75)**2-((y+.32)*1.6)**2)
    dust=np.maximum(0,cloud(.55*x,.55*y,10)*.32+.45)
    ray=np.exp(-((y+.75+.27*x)/.18)**2)*np.exp(-((x+1.6)/1.4)**2)
    sky=rgb(.012+.045*haze*dust+.026*ray,.023+.095*haze*dust+.049*ray,.051+.13*haze*dust+.078*ray)
    for _ in range(int(w*h/1200)):
        px,py=rng.integers(w),rng.integers(h); v=rng.uniform(.1,.72)**1.6
        sky[py,px]+=[v*.86,v*.94,v]
        if v>.47:
            for dx,dy,power in [(-1,0,.25),(1,0,.25),(0,-1,.13),(0,1,.13)]:
                if 0<=px+dx<w and 0<=py+dy<h: sky[py+dy,px+dx]+=v*power
    save('sky',sky)
    rr=x*x+y*y; r=np.sqrt(rr); z=np.sqrt(np.maximum(0,1-rr))
    longitude=np.arctan2(x,z); latitude=np.arcsin(np.clip(y,-1,1))
    turb=cloud(1.65*longitude,2.4*latitude,8)
    fine=cloud(6*longitude,13*latitude,9)
    bands=np.sin(26*latitude+2.9*turb+.7*np.sin(3*longitude)+.62*fine)
    pattern=.5+.32*bands+.18*turb
    # Atmospheric winds and storm with a warm terminator on a deep cerulean globe.
    storm=np.exp(-((longitude+.23)/.28)**2-((latitude+.27)/.13)**2)
    pattern+=.25*storm*np.sin(40*np.sqrt((longitude+.23)**2+5*(latitude+.27)**2))
    lit=np.maximum(0,-.65*x-.51*y+.33*z)**.78
    limb=(1-z)**3*np.clip((-.66*x-.53*y+.60)*.70,.04,1)
    surface=(rgb(.08+.28*pattern,.28+.24*pattern,.39+.25*pattern)*
             (.16+.84*lit[...,None])+limb[...,None]*[.45,.74,.76])
    surface+=np.power(np.maximum(0,1-np.abs((-.65*x-.51*y+.33*z)-.09)*5),4)[...,None]*[.08,.056,.026]
    alpha=np.clip((1-r)*h*.295+.5,0,1)
    save('pelagos',surface,alpha)
    planet_z=.52-.14*z
    save('pelagos_z',rgb(planet_z,planet_z,planet_z))
    theta=np.deg2rad(-18); u=x*np.cos(theta)+y*np.sin(theta)
    v=(-x*np.sin(theta)+y*np.cos(theta))/.32
    rho=np.sqrt(u*u+v*v); angle=np.arctan2(v,u)
    # Bands, Cassini-like divisions, broken dust and fine illuminated filaments.
    core=np.clip((rho-1.19)/.045,0,1)*np.clip((1.89-rho)/.08,0,1)
    radial=.5+.5*np.sin(rho*137+.9*np.sin(rho*37))
    gap=1-.96*np.exp(-((rho-1.62)/.034)**2)
    spokes=.89+.11*np.sin(angle*9+rho*19)*np.cos(angle*6-rho*35)
    grain=rng.uniform(.69,1,rho.shape)
    trans=core*gap*(.33+.60*radial)*spokes*grain
    fine_rings=np.exp(-((rho-1.94)/.006)**2)*.64+np.exp(-((rho-1.14)/.004)**2)*.42
    trans=np.clip(trans+fine_rings,0,1)
    warm=np.clip(.65+.24*np.sin(rho*44+2*radial),0,1)
    ring=rgb(.76+.24*radial,.41+.37*warm,.19+.35*warm)*(.81+.19*np.cos(angle+.5))[...,None]
    ring_z=.52-.14*v*math.sqrt(1-.32**2)
    save('annulus',ring,trans); save('annulus_z',rgb(ring_z,ring_z,ring_z))

def key(a,b,duration):
    return {'base':a,'keys':[{'t':0,'v':a,'ease':'in_out'},
                             {'t':duration,'v':b,'ease':'linear'}]}

def make_project(folder, cli, w, h, secs, fps, mcp=None):
    project=folder/'Periapsis.kimo'
    if project.exists(): raise SystemExit(f'Refusing to overwrite {project}. Use a fresh output directory.')
    def call(name,**args):
        if mcp is not None: return mcp.call(name, **args)
        r=subprocess.run([cli,'--json','-q','call',name,'--args',json.dumps(args),'--project',str(project)],
                         stdout=subprocess.PIPE,check=True,text=True)
        return json.loads(r.stdout)
    call('project_set',width=w,height=h,fps=fps)
    ids={}
    for name in ['sky','pelagos','annulus','pelagos_z','annulus_z']:
        track=call('add_track')['track_id']; aid=call('import_media',path=str(folder/(name+'.png')))['asset_id']
        ids[name]=call('add_clip',track_id=track,source_type='media',asset_id=aid,start=0,duration=secs,fit='stretch')['clip_id']
    tr=call('add_track')['track_id']
    owner=call('add_clip',track_id=tr,source_type='solid',color=[0,0,0],start=0,duration=secs)['clip_id']
    # Transform the annulus color and its registered Z map in lockstep.
    spin={'rotation':key(-10,12,secs),'edge':'transparent'}
    def node(id,kind,params=None,**inputs):
        n={'id':id,'type':kind}; n.update({'params':params} if params else {}); n.update({'inputs':inputs} if inputs else {}); return n
    nodes=[node(i,'input') for i in ids]
    nodes.extend([node('ring','affine',spin,source='annulus'),node('ringZ','affine',spin,source='annulus_z'),
                  node('sorted','depth_merge',{'near':'dark','softness':.008},a='pelagos',b='ring',depth_a='pelagos_z',depth_b='ringZ'),
                  node('atmo','bloom',{'threshold':.46,'knee':.15,'intensity':.34,'scatter':.79,'levels':7},source='sorted'),
                  node('scene','blend',{'mode':'normal'},a='sky',b='atmo'),
                  node('camera','affine',{'scale_x':key(1,1.14,secs),'scale_y':key(1,1.14,secs),'x':key(0,-.028*w,secs),
                                          'y':key(0,.012*h,secs),'edge':'clamp'},source='scene')])
    call('add_vfx_graph',clip_id=owner,graph={'nodes':nodes,'output':'camera'},clip_inputs=ids,hide_inputs=True,fade=0)
    if mcp is not None: call('save_project',path=str(project))
    for name,t in [('first',0),('hero',secs/2),('last',secs-1/fps)]:
        call('render_frame',time=t,path=str(folder/(name+'.png')))
    if mcp is not None:
        call('export',path=str(folder/'Periapsis.mp4'),start=0,end=secs)
        return
    subprocess.run([cli,'--json','-q','export',str(project),str(folder/'Periapsis.mp4'),'--range',f'0:{secs}'],check=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--out',required=True,type=Path); p.add_argument('--cli',default='kimo')
    p.add_argument('--width',default=960,type=int);p.add_argument('--height',default=540,type=int)
    p.add_argument('--seconds',default=3.,type=float);p.add_argument('--fps',default=24,type=int)
    p.add_argument('--plates-only',action='store_true');p.add_argument('--mcp',help='use this kimo-mcp binary instead of the CLI')
    a=p.parse_args(); out=a.out.resolve()
    if a.width<=0 or a.height<=0 or a.width%2 or a.height%2 or a.seconds<=0 or a.fps<=0: p.error('use positive even dimensions, duration and fps')
    if out.exists() and any(out.iterdir()): p.error('use a new or empty output directory')
    out.mkdir(parents=True,exist_ok=True);plates(out,a.width,a.height)
    if not a.plates_only:
        if a.mcp:
            sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
            from mcp_client import Kimo
            with Kimo(a.mcp) as client: make_project(out,None,a.width,a.height,a.seconds,a.fps,client)
        else: make_project(out,a.cli,a.width,a.height,a.seconds,a.fps)

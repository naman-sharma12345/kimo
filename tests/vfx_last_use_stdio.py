#!/usr/bin/env python3
"""Actual old/new MCP graph output comparison with named aliases, fan-out and a sequential blend/matte chain.
Small default native regression. --hd benchmarks two full 1080p PNG16 frames on one admitted worker;
this includes export I/O and does not claim a production-quality movie speedup.
"""
import argparse,hashlib,json,os,struct,subprocess,sys,tempfile,time
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'examples'))
from mcp_client import Kimo

def run(binary,dest,w,h,frames):
    dest.mkdir(parents=True)
    env={'KIMO_THREADS':'1','KIMO_MEM_MB':'4096','KIMO_OBSERVE':'off','KIMO_INLINE_IMAGES':'0',
         'KIMO_SPECTATOR':'off','KIMO_AUTO_PROXY':'off'}
    with patch.dict(os.environ,env),Kimo(str(binary),timeout=240) as k:
        c=k.call;fps=24;dur=frames/fps
        c('project_set',width=w,height=h,fps=fps)
        def plane(fill,scale):
            track=c('add_track')['track_id']
            return c('add_shape',track_id=track,shape='rect',width=round(w*scale),height=round(h*scale),
                     fill=fill,corner_radius=4,start=0,duration=dur)['clip_id']
        plate=plane([0.76,0.29,0.12,0.72],0.55)
        owner=plane([0.12,0.28,0.65,0.6],0.75)
        nodes=[{'id':'x','type':'input'},{'id':'y','type':'input'},
               {'id':'gen','type':'shape','params':{'shape':'circle','radius':0.19,'feather':0.12,'color':[0.72,0.2,0.48]}},
               {'id':'same','type':'blend','inputs':{'a':'gen','b':'gen'},'params':{'mode':'screen','opacity':0.52}},
               {'id':'fan1','type':'mask_apply','inputs':{'source':'same','mask':'x'},'params':{'channel':'alpha'}},
               {'id':'fan2','type':'mask_apply','inputs':{'source':'same','mask':'y'},'params':{'channel':'red','invert':1}},
               {'id':'join','type':'blend','inputs':{'a':'fan1','b':'fan2'},'params':{'mode':'overlay','opacity':0.65}},
               {'id':'ext','type':'blend','inputs':{'a':'x','b':'y'},'params':{'mode':'add','opacity':0.34}}]
        previous='join'
        for i in range(4):
            b=f'blend{i}';m=f'matte{i}'
            nodes.append({'id':b,'type':'blend','inputs':{'a':previous,'b':'ext'},'params':{'space':'native','opacity':0.46}})
            nodes.append({'id':m,'type':'mask_apply','inputs':{'source':b,'mask':'__frame__'},'params':{'channel':'alpha'}})
            previous=m
        c('add_vfx_graph',clip_id=owner,graph={'nodes':nodes,'output':previous},clip_inputs={'x':plate,'y':plate},hide_inputs=True)
        st=time.monotonic();q=c('export_alpha',path=str(dest/'f_%04d.png'),format='png16',start=0,end=dur)
        ms=(time.monotonic()-st)*1000
        assert abs(q['duration']-dur)<1e-7,q
        paths=sorted(dest.glob('f_*.png'));assert len(paths)==frames,paths
        hashes=[];centers=[];corners=[]
        for path in paths:
            data=subprocess.check_output(['ffmpeg','-v','error','-threads','1','-i',str(path),'-pix_fmt','rgba64le','-threads','1','-f','rawvideo','-'])
            assert len(data)==w*h*8
            hashes.append(hashlib.sha256(data).hexdigest())
            centers.append(struct.unpack_from('<4H',data,((h//2)*w+w//2)*8))
            corners.append(struct.unpack_from('<4H',data,0))
        assert all(0<p[3]<65535 for p in centers),centers
        assert all(p[3]==0 for p in corners),corners
        info=c('kimo_info')
        return {'commit':info.get('commit'),'profile':info.get('profile'),'resolution':[w,h],
                'frames':frames,'export_ms':ms,'hashes':hashes,'centers':centers,'corners':corners}

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--baseline',type=Path,required=True);p.add_argument('--hd',action='store_true');args=p.parse_args()
    w,h,n=(1920,1080,2) if args.hd else (320,180,4)
    with tempfile.TemporaryDirectory(prefix='kimo-last-use-') as td:
        old=run(args.baseline.resolve(),Path(td)/'old',w,h,n)
        new=run(args.binary.resolve(),Path(td)/'new',w,h,n)
        assert old['hashes']==new['hashes'],(old,new)
        print(json.dumps({'baseline':old,'candidate':new,'exact_png16_pixels':True},indent=2))
if __name__=='__main__':main()

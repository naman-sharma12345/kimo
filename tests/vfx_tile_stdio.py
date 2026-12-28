#!/usr/bin/env python3
"""MCP proof: same native binary, full-frame vs strictly pointwise row tiles.
No external footage; one generated, shared-fanout 16-plate composite. Default 640x360;
--hd tests full 1080p. Exact decoded PNG16s, actual end-to-end timing and process RSS
(on Linux), not a general movie-speed claim.
"""
import argparse,hashlib,json,os,struct,subprocess,sys,tempfile,time
from pathlib import Path
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'examples'))
from mcp_client import Kimo

def rss_kib(pid):
    try:
        fields=dict(line.split(':',1) for line in Path(f'/proc/{pid}/status').read_text().splitlines() if ':' in line)
        return {k:int(fields[k].split()[0]) for k in ('VmRSS','VmHWM')}
    except (OSError,KeyError,ValueError):return None

def graph(mixed=False):
    nodes=[{'id':f'plate_{i:02}','type':'solid','params':{'color':[i/16,0.2,0.65,0.18+i/28]}} for i in range(16)]
    leaves=[n['id'] for n in nodes]
    def reduce(prefix,mode):
        cur=leaves.copy();idx=0
        while len(cur)>1:
            nxt=[]
            for j in range(0,len(cur),2):
                if j+1==len(cur):nxt.append(cur[j]);continue
                ident=f'{prefix}_{idx:02}';idx+=1
                nodes.append({'id':ident,'type':'blend','inputs':{'a':cur[j],'b':cur[j+1]},'params':{'mode':mode,'space':'native','opacity':0.72}});nxt.append(ident)
            cur=nxt
        return cur[0]
    a=reduce('beauty','normal');b=reduce('coverage','screen')
    nodes.extend([{'id':'x','type':'input'},{'id':'y','type':'input'},
                  {'id':'merged','type':'mask_apply','inputs':{'source':a,'mask':b},'params':{'channel':'alpha'}},
                  {'id':'held','type':'blend','inputs':{'a':'merged','b':'x'},'params':{'space':'native','opacity':0.4}},
                  {'id':'masked','type':'mask_apply','inputs':{'source':'held','mask':'y'},'params':{'channel':'alpha'}},
                  {'id':'out','type':'mask_apply','inputs':{'source':'masked','mask':'__frame__'},'params':{'channel':'alpha'}}])
    if mixed:
        # One full-domain spatial operation with a branch still live, plus
        # the production Porter-Duff operator in the following island.
        held=next(n for n in nodes if n['id']=='held')
        held['inputs']['a']='glow'
        nodes.extend([{'id':'bloom','type':'bloom','inputs':{'source':'merged'},'params':{'levels':4,'threshold':0.15,'intensity':0.5}},
                      {'id':'glow','type':'alpha_composite','inputs':{'backdrop':'bloom','source':a},
                       'params':{'op':'source_atop','space':'native','source_opacity':0.25}}])
    return {'nodes':nodes,'output':'out'}

def run(binary,dest,w,h,tiled,mixed):
    dest.mkdir(parents=True)
    env={'KIMO_VFX_TILES':'on' if tiled else 'off','KIMO_THREADS':'1','KIMO_MEM_MB':'4096',
         'KIMO_INLINE_IMAGES':'0','KIMO_OBSERVE':'off','KIMO_SPECTATOR':'off','KIMO_AUTO_PROXY':'off'}
    with patch.dict(os.environ,env),Kimo(str(binary),timeout=240) as k:
        c=k.call;duration=1/24
        c('project_set',width=w,height=h,fps=24,render_quality='current')
        def shape(fill,scale):
            tr=c('add_track')['track_id']
            return c('add_shape',track_id=tr,shape='rect',width=round(w*scale),height=round(h*scale),corner_radius=4,fill=fill,start=0,duration=duration)['clip_id']
        plate=shape([0.76,0.29,0.12,0.72],0.55);owner=shape([0.12,0.28,0.65,0.6],0.75)
        c('add_vfx_graph',clip_id=owner,graph=graph(mixed),clip_inputs={'x':plate,'y':plate},hide_inputs=True,fade=0,mix=1)
        before=rss_kib(k.p.pid);st=time.monotonic()
        q=c('export_alpha',path=str(dest/'f_%04d.png'),format='png16',start=0,end=duration)
        ms=(time.monotonic()-st)*1000;after=rss_kib(k.p.pid)
        assert abs(q['duration']-duration)<1e-7,q
        paths=sorted(dest.glob('f_*.png'));assert len(paths)==1,paths
        raw=subprocess.check_output(['ffmpeg','-v','error','-threads','1','-i',str(paths[0]),'-pix_fmt','rgba64le','-threads','1','-f','rawvideo','-'])
        assert len(raw)==w*h*8
        center=struct.unpack_from('<4H',raw,((h//2)*w+w//2)*8);corner=struct.unpack_from('<4H',raw,0)
        assert 0<center[3]<65535 and corner[3]==0,(center,corner)
        # The untouched central owner is exactly alpha 0.6. A zero-mix
        # graph would reproduce that value, giving a misleading fast A/B.
        ungraded_alpha=round(0.6*65535)
        assert abs(center[3]-ungraded_alpha)>1000,(center,ungraded_alpha)
        info=c('kimo_info')
        return {'commit':info.get('commit'),'profile':info.get('profile'),'tiled':tiled,'mixed':mixed,'resolution':[w,h],
                'complete_export_ms':ms,'rss_before_kib':before,'rss_after_kib':after,'sha256':hashlib.sha256(raw).hexdigest(),
                'decoded_pixel_bytes':len(raw),'ungraded_center_alpha16':ungraded_alpha,'center_rgba16':center,'corner_rgba16':corner}

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--hd',action='store_true');p.add_argument('--mixed',action='store_true');a=p.parse_args()
    w,h=(1920,1080) if a.hd else (640,360)
    with tempfile.TemporaryDirectory(prefix='kimo-vfx-tile-ab-') as td:
        old=run(a.binary.resolve(),Path(td)/'full',w,h,False,a.mixed);new=run(a.binary.resolve(),Path(td)/'tiles',w,h,True,a.mixed)
        assert old['sha256']==new['sha256'],(old,new)
        print(json.dumps({'full':old,'tiles':new,'exact_png16_pixels':True},indent=2))
if __name__=='__main__':main()

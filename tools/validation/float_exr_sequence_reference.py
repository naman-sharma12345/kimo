#!/usr/bin/env python3
"""Actual Kimo transparent EXR sequence, independent ASWF OpenEXR oracle.

Run with the rebuilt native MCP executable and ASWF OpenEXR 3.5+ / NumPy.
The source patterns and OVER are generated mathematically, not by Kimo.
No image synthesis, display conversion, external compositor or music.
"""
import argparse, hashlib, json, struct, sys
from pathlib import Path
import numpy as np
import OpenEXR as exr
ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'examples'))
from mcp_client import Kimo
W,H=260,258
FPS=24000/1001

def sha(path):
    h=hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda:f.read(1<<20),b""):h.update(block)
    return h.hexdigest()
def patterns():
    y,x=np.indices((H,W),dtype=np.int32)
    b=np.stack([(x%17)/4-1,3+(y%13)/8,np.full_like(x,.5,dtype=np.float32),(x+y)%4/4],axis=-1).astype('<f4')
    f=np.stack([np.full_like(x,8),np.full_like(x,-.25,dtype=np.float32),(y%9)/4,np.where(x%3==0,.5,0.)],axis=-1).astype('<f4')
    return b,f

def kimopx(path,array):path.write_bytes(b'KIMOPX01'+struct.pack('<II',W,H)+array.tobytes(order='C'))

def expected(b,f,index,alpha):
    fg=f if index==3 else np.zeros_like(f)
    a=fg[...,3]+b[...,3]*(1-fg[...,3])
    rgb=fg[...,:3]*fg[...,3,None]+b[...,:3]*b[...,3,None]*(1-fg[...,3,None])
    if alpha=='straight':
        rgb=np.divide(rgb,a[...,None],out=np.zeros_like(rgb),where=a[...,None]!=0)
    return np.concatenate((rgb,a[...,None]),axis=-1)

def inspect(dir,b,f,alpha):
    manifest=json.loads((dir/'manifest.json').read_text());assert manifest['alpha_mode']==alpha and manifest['fps']==FPS
    assert manifest['start_frame']==2 and manifest['frame_count']==3 and manifest['end_frame_exclusive']==5
    assert len(list(dir.iterdir()))==4; maxerr=0.;hdr=0.;negative=0;transparent=0
    for rec in manifest['frames']:
        i=rec['frame'];path=dir/rec['file'];assert path.name==f'frame_{i:08}.exr' and rec['sha256']==sha(path)
        assert rec['bytes']==path.stat().st_size and rec['time_seconds']==i/FPS
        with exr.File(str(path),separate_channels=True) as q:
            header=q.header();assert header['compression']==exr.PIZ_COMPRESSION and header['tiles'].mode==exr.ONE_LEVEL
            assert header['kimoAlphaMode']==alpha and header['kimoTimelineFrame']==i
            assert header['kimoTimelineSeconds']==i/FPS and header['kimoProjectFps']==FPS
            channels=q.channels();assert set(channels)==set('RGBA') and all(channels[k].pixels.dtype==np.float32 for k in 'RGBA')
            data=np.stack([channels[k].pixels for k in 'RGBA'],axis=-1)
        want=expected(b,f,i,alpha);assert data.shape==(H,W,4);assert np.array_equal(data[...,3],want[...,3]);err=float(np.max(np.abs(data-want)));assert err<3e-6,err
        maxerr=max(maxerr,err);hdr=max(hdr,float(data[...,:3].max()));negative+=int((data[...,:3]<0).any(axis=-1).sum());transparent+=int((data[...,3]==0).sum())
    assert hdr>1 and negative>0 and transparent>0
    return dict(alpha_mode=alpha,all_pixels=3*W*H,maximum_absolute_error=maxerr,peak_HDR=hdr,negative_rgb_pixels=negative,transparent_pixels=transparent,manifest_sha256=sha(dir/'manifest.json'))

def main():
    ap=argparse.ArgumentParser();ap.add_argument('--exe',required=True,type=Path);ap.add_argument('--out',required=True,type=Path);a=ap.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);exe=a.exe.resolve()
    b,f=patterns(); bp=out/'back.kimopx';fp=out/'front.kimopx';kimopx(bp,b);kimopx(fp,f);proof=[]
    with Kimo(exe=str(exe),timeout=120) as k:
        k.call('new_project',width=W,height=H,fps=FPS,render_quality='current')
        k.call('set_color_pipeline',settings=dict(enabled=True,working_gamut=0,input_gamut=0,input_transfer=0,output_transfer=1,tone_map=True,gamut_compress=True))
        for path,start,count in [(bp,0,10),(fp,3,1)]:
            asset=k.call('import_media',path=str(path))['asset_id'];track=k.call('add_track')['track_id']
            k.call('add_clip',track_id=track,source_type='media',asset_id=asset,start=start/FPS,duration=count/FPS)
        for alpha in ('associated','straight'):
            dest=out/alpha;k.call('export_scene_linear_exr_sequence',dest_dir=str(dest),start_frame=2,frame_count=3,alpha_mode=alpha)
            proof.append(inspect(dest,b,f,alpha))
    result={'binary':str(exe),'binary_sha256':sha(exe),'ASWF_OpenEXR_version':exr.__version__,'dimensions':[W,H],'fps':FPS,'proof':proof}
    (out/'proof.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))
if __name__=='__main__':main()

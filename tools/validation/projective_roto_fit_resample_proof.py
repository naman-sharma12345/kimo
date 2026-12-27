#!/usr/bin/env python3
"""Reproduce actual fit geometry drift on an unbound sharp RGB stripe.
Usage (after building MCP): PYTHONPATH=<OpenEXR SDK> python3
projective_roto_fit_resample_proof.py <actual-MCP> <new-directory>
No external source/download; same exact generated image as native test.
"""
import json,os,sys,hashlib
from pathlib import Path
import numpy as np,OpenEXR
base=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(base/'examples'))
from mcp_client import Kimo
out=Path(sys.argv[2]).resolve()
out.mkdir(parents=True,exist_ok=False)
w,h=33,19
(out/'edge.png').write_bytes((base/'crates/kimo-core/tests/fixtures/roto-resample-edge.png').read_bytes())
bin=Path(sys.argv[1])
os.environ['KIMO_INLINE_IMAGES']='0';os.environ['KIMO_OBSERVE']='off'
with Kimo(exe=str(bin),timeout=60) as k:
 c=k.call;c('new_project',width=64,height=48,fps=24);c('project_set',render_quality='current')
 config=dict(enabled=True,input_gamut=0,input_transfer=0,working_gamut=0,tone_map=False,gamut_compress=False)
 c('set_color_pipeline',settings={**config,'linear_resample':False})
 aid=c('import_media',path=str(out/'edge.png'))['asset_id'];track=c('add_track')['track_id']
 clip=c('add_clip',track_id=track,asset_id=aid,source_type='media',start=0,duration=1,fit='cover')['clip_id']
 c('render_float_exr',time=.5,path=str(out/'ffmpeg-fit.exr'))
 c('set_color_pipeline',settings={**config,'linear_resample':True})
 c('render_float_exr',time=.5,path=str(out/'linear-fit.exr'))
def read(p):
 with OpenEXR.File(str(p),separate_channels=True) as f:return f.channels()['R'].pixels
def edges(v):
 r=v[24].astype(float)
 crossings=[]
 for x in range(63):
  if (r[x]<.5)!=(r[x+1]<.5):crossings.append(x+.5+(.5-r[x])/(r[x+1]-r[x]))
 return crossings
f=read(out/'ffmpeg-fit.exr');n=read(out/'linear-fit.exr')
p,fitted=edges(f),edges(n)
assert len(p)==len(fitted)==2,(p,fitted)
delta=np.asarray(fitted)-np.asarray(p)
report=dict(actual_binary=bin.name,source_dims=[w,h],project_dims=[64,48],fit="cover",
    ffmpeg_fit_half_value_crossings=p,native_linear_fit_half_value_crossings=fitted,edge_shift_pixels=delta.tolist(),
    max_pixel_difference=float(np.max(np.abs(f-n))),source_sha256=hashlib.sha256((out/'edge.png').read_bytes()).hexdigest())
assert np.max(np.abs(delta))>.05,report
(out/'proof.json').write_text(json.dumps(report,indent=2)+'\n')
print(json.dumps(report,indent=2))

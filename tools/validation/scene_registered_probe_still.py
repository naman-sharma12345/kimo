#!/usr/bin/env python3
"""Optional sharper single-frame native lighting proof. The actual original
CC0 VP8 frame is decoded at PTS 0.04, avoiding derivative upscaling."""
import argparse,json,subprocess,copy
from pathlib import Path
import numpy as np
from scene_registered_probe_stock import dome_at
from scene_registered_absorber_stock import authored_gel,authored
from scene_registered_sequence_reference import Kimo,sha,write_sequence,read,fname,wordsha
from scene_registered_probe_reference import C
from scene_registered_composite_stock import display

W,H=480,270;ORIGINAL='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb'

def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);assert sha(stock)==ORIGINAL
    pts=subprocess.run(['ffprobe','-v','error','-select_streams','v:0','-read_intervals','%+0.1','-show_entries','frame=best_effort_timestamp_time','-of','csv=p=0',str(stock)],capture_output=True,text=True,check=True).stdout.splitlines()
    assert pts[:2]==['0.000000','0.040000']
    raw=subprocess.run(['ffmpeg','-v','error','-threads','1','-filter_threads','1','-i',str(stock),'-an','-vf',f'select=eq(n\\,1),scale={W}:{H}:flags=lanczos',
                     '-frames:v','1','-pix_fmt','rgb48le','-f','rawvideo','pipe:1'],capture_output=True,check=True).stdout
    p=np.frombuffer(raw,'<u2').reshape(H,W,3).astype(float)/65535.
    p=np.where(p<=.04045,p/12.92,((p+.055)/1.055)**2.4).astype('f4');p=np.concatenate([p,np.ones((H,W,1),'f4')],-1)
    _,dg=write_sequence(out/'reviewed-original-frame',[p],first=1,rate=(25,1));tex=authored_gel(out);probe,_=dome_at(out)
    a=authored(out/'reviewed-original-frame',dg,out/'native-still',tex)
    a['scene']['lights']=[];a['options']['ambient_irradiance']=[.32,.37,.44]
    a['options']['pixel_grid']=1;a['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    a['reviewed_environment']=probe
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);row=r['package']['frames'][0];q=read(out/'native-still'/fname(1),1,(25,1))
        assert wordsha(q)==row['straight_rgba_f32le_sha256']
    np.testing.assert_array_equal(q[:35].view('u4'),p[:35].view('u4'))
    png=out/'native-hdri-medallion.png';display(q).save(png)
    summary=dict(binary_sha256=sha(exe),stock_sha256=ORIGINAL,source='bellergy / CC0 1.0',source_pts_seconds='.040',
        real_native_size=[W,H],native_scene_linear_hash=wordsha(q),png_sha256=sha(png),
        probe=r['environment_stats'],frame_stats=r['frame_stats'],ray_plan=r['planned_rays'],
        native_peak=float(q[...,:3].max()))
    (out/'proof.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

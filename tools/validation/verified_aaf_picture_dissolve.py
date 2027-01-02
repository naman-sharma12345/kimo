"""Verified native AAF source-handle dissolve on the actual independently authored W41 portable foreign AAF.
All original source pin identities checked; actual native ten-bit words independently decoded.
"""
import argparse,base64,hashlib,json,os,shutil,wave,subprocess
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw
from managed_native_vfr_highbit import oracle_native,native,P422
from managed_native_vfr_stock import expected
from verified_vfr_stock import Kimo,file_sha
from verified_foreign_aaf_av_stock import image,reject,W,H,N,APF,START,ROWS,COUNT
CUT=14;BEFORE=AFTER=2

def pcm_data(p):
    with wave.open(str(p),'rb') as w:
        assert (w.getnchannels(),w.getsampwidth(),w.getframerate())==(2,3,48000)
        b=np.frombuffer(w.readframes(w.getnframes()),np.uint8).reshape(-1,2,3).astype(np.int32)
    q=b[:,:,0]|b[:,:,1]<<8|b[:,:,2]<<16
    return np.where(q&(1<<23),q-(1<<24),q)

def verify_mix(k,q):
    r=k.call('read_samples',target='mix',start=START/25,end=(START+COUNT)/25,channels='all',stage='post_mix',format='base64_f32le',max_samples=len(q))
    got=np.frombuffer(base64.b64decode(r['data']),'<f4').reshape(2,-1);want=(q.T.astype(np.float64)/8388608).astype('<f4')
    np.testing.assert_array_equal(got.view('<u4'),want.view('<u4'))
    return {'words':got.size,'sha256':hashlib.sha256(got.tobytes()).hexdigest()}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--engine',type=Path,required=True);ap.add_argument('--out',type=Path,required=True);ap.add_argument('--reviewed-w41-package',type=Path,required=True);ap.add_argument('--project-sha256',required=True);ap.add_argument('--prior-engine',type=Path)
    a=ap.parse_args();a.engine=a.engine.resolve();a.out=a.out.resolve();a.reviewed_w41_package=a.reviewed_w41_package.resolve();a.out.mkdir(parents=True,exist_ok=False)
    source=a.reviewed_w41_package/'project.kimo';assert file_sha(source)==a.project_sha256
    work=a.out/'reviewed-copy';shutil.copytree(a.reviewed_w41_package,work);p=work/'project.kimo';assert file_sha(p)==a.project_sha256
    d=json.loads(p.read_text());assert d['kimo']['schema_version']==38 and (d['width'],d['height'],d['fps'])==(W,H,25)
    bindings=list(d['editorial']['verified_external_aaf'].values());assert len(bindings)==1;binding=bindings[0];members=binding['source_members']
    vids=[m for m in members if m['kind']=='picture'];snd=[m for m in members if m['kind']=='sound'];assert len(vids)==len(snd)==2
    for id,pin in d['editorial']['pinned_media'].items():
        f=work/d['assets'][id]['path'];assert file_sha(f)==pin['sha256'] and f.stat().st_size==pin['bytes']
    words=W*H*4;actual=[]
    for m in vids:
        b=native(work/d['assets'][m['asset_id']]['path'],P422);assert len(b)==N*words
        fs=[b[i*words:(i+1)*words] for i in range(N)]
        assert [hashlib.sha256(x).hexdigest() for x in fs]==d['editorial']['original_vfr'][m['asset_id']]['native_10bit_yuv_frame_sha256']
        actual.append([expected(oracle_native(x,P422,W,H),0) for x in fs])
    q=[pcm_data(work/d['assets'][m['asset_id']]['path']) for m in snd]
    nominal=[np.zeros((H,W,4),np.float32) for _ in range(COUNT)];mix=np.zeros((COUNT*APF,2),np.int32)
    for start,n,v,s in ROWS:
        if v is None:continue
        nominal[start:start+n]=actual[v[0]][v[1]:v[1]+n];mix[start*APF:(start+n)*APF]=q[s[0]][s[1]:s[1]+n*APF]
    result=list(nominal)
    for i in range(4):
        l=actual[1][7+i];r=actual[0][8+i];w=i/4
        result[CUT-BEFORE-START+i]=l.copy() if i==0 else ((1-w)*l.astype(np.float64)+w*r.astype(np.float64)).astype('<f4')
    negatives={};metrics=[];thumbs=[]
    with Kimo(str(a.engine)) as k:
        k.call('load_project',path=str(p));before=k.call('get_project')
        track=next(t for t in before['tracks'] if len(t['clips'])==3 and t['clips'][1]['source']['asset']==vids[1]['asset_id'])
        l,r=track['clips'][1:];args=dict(left_clip_id=l['id'],right_clip_id=r['id'],before_frames=2,after_frames=2)
        pcm0=verify_mix(k,mix);plan=k.call('plan_verified_picture_dissolve',**args)
        assert plan['record_range_half_open']==[12,16] and plan['left_source_range_half_open']==[7,11] and plan['right_source_range_half_open']==[8,12] and plan['plan']['backend']=='aaf_cfr25'
        negatives['stale-digest']=reject(k,'apply_verified_picture_dissolve','digest',**args,expected_plan_sha256='0'*64)
        negatives['nominal-range']=reject(k,'plan_verified_picture_dissolve','nominal',**{**args,'after_frames':3})
        # Independent physical missing handle: outgoing source slip remains
        # within native source for its nominal four frames but hidden tail is absent.
        gid=next(gid for gid,g in before['editorial']['av_links'].items() if any(m['clip_id']==l['id'] for m in g['members']))
        k.call('edit_linked_av',group_id=gid,kind='slip',delta_frames=2)
        negatives['physical-missing-handle']=reject(k,'plan_verified_picture_dissolve','handles',**args)
        k.call('undo');assert k.call('get_project')['tracks']==before['tracks'] and k.call('get_project')['editorial']['av_links']==before['editorial']['av_links']
        k.call('apply_verified_picture_dissolve',**args,expected_plan_sha256=plan['plan_sha256'])
        after=k.call('get_project');assert after['tracks']==before['tracks'] and after['editorial']['av_links']==before['editorial']['av_links'] and verify_mix(k,mix)==pcm0
        exr=a.out/'native-programme';k.call('export_scene_linear_exr_sequence',dest_dir=str(exr),start_frame=START,frame_count=COUNT,alpha_mode='straight')
        for i,w in enumerate(result):
            m,t=image(exr/f'frame_{START+i:08d}.exr',w);metrics.append(m);thumbs.append(t)
        k.call('save_project',path=str(p));assert json.loads(p.read_text())['kimo']['schema_version']==39
        if a.prior_engine:
            with Kimo(str(a.prior_engine.resolve())) as old:negatives['old-reader']=reject(old,'load_project','schema_version 39',path=str(p))
        k.call('load_project',path=str(p));assert verify_mix(k,mix)==pcm0
        pack=a.out/'collected';v=k.call('collect_verified_original_media',dest_dir=str(pack));assert v['verified_assets']==5
        k.call('open_verified_project_package',directory=str(pack),manifest_sha256=v['manifest_sha256']);assert verify_mix(k,mix)==pcm0
        relocated=a.out/'relocated-frames';k.call('export_scene_linear_exr_sequence',dest_dir=str(relocated),start_frame=CUT-BEFORE,frame_count=BEFORE+AFTER,alpha_mode='straight')
        for i in range(4):assert image(relocated/f'frame_{CUT-BEFORE+i:08d}.exr',result[CUT-BEFORE+i-START])[0]['sha256']==metrics[CUT-BEFORE+i-START]['sha256']
        package=json.loads((pack/'project.kimo').read_text());live=pack/package['assets'][vids[1]['asset_id']]['path'];stamp=live.stat();sentinel=a.out/'same-stat-refused.exr';sentinel.write_bytes(b'prior immutable destination');old=file_sha(sentinel)
        with live.open('r+b') as f:f.seek(100);b=f.read(1);f.seek(100);f.write(bytes([b[0]^1]))
        os.utime(live,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        try:negatives['stale-original']=reject(k,'render_float_exr',None,time=CUT/25,path=str(sentinel));assert file_sha(sentinel)==old
        finally:
            with live.open('r+b') as f:f.seek(100);f.write(b)
            os.utime(live,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
        # Actual ordinary multi-frame movie exporter (not the per-frame EXR path).
        # Lossless encoder control isolates exact first frame and actual transition-vs-cut differences.
        mov=a.out/'transition-batch.mp4';control=a.out/'nominal-batch.mp4'
        opts=dict(start=(CUT-BEFORE)/25,end=(CUT+AFTER)/25,audio=False,crf=0)
        k.call('export',path=str(mov),**opts)
        k.call('clear_verified_picture_dissolve',right_clip_id=r['id']);assert verify_mix(k,mix)==pcm0
        k.call('export',path=str(control),**opts)
        def codes(path):
            b=subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:v:0','-pix_fmt','rgb24','-f','rawvideo','-']);return np.frombuffer(b,np.uint8).reshape(-1,H,W,3)
        moved,cut=codes(mov),codes(control);assert moved.shape==cut.shape==(4,H,W,3)
        np.testing.assert_array_equal(moved[0],cut[0]);assert all(np.any(moved[i]!=cut[i]) for i in range(1,4))
        batch={'transition_sha256':file_sha(mov),'nominal_sha256':file_sha(control),'frames':4,'per_frame_rgb8_differences':[int(np.count_nonzero(moved[i]!=cut[i])) for i in range(4)]}
        nominal_again=a.out/'clear-exr';k.call('export_scene_linear_exr_sequence',dest_dir=str(nominal_again),start_frame=CUT,frame_count=1,alpha_mode='straight');image(nominal_again/f'frame_{CUT:08d}.exr',nominal[CUT-START]);k.call('undo');assert verify_mix(k,mix)==pcm0
        restored=a.out/'undo-exr';k.call('export_scene_linear_exr_sequence',dest_dir=str(restored),start_frame=CUT,frame_count=1,alpha_mode='straight');image(restored/f'frame_{CUT:08d}.exr',result[CUT-START])
    panel=Image.new('RGB',(W*4,H*2+80),(18,25,33));dr=ImageDraw.Draw(panel);dr.text((12,12),'Native AAF source-handle transition | exact source picture and independent recorder clock',fill='white')
    for j,i in enumerate(range(CUT-BEFORE-START,CUT+AFTER-START)):
        prev=Image.fromarray(np.uint8(np.clip(nominal[i][...,:3],0,1)**(1/2.2)*255+.5));panel.paste(prev,(W*j,34));panel.paste(thumbs[i],(W*j,H+56));dr.text((W*j+8,H+36),f'Nominal {START+i}',fill='white');dr.text((W*j+8,2*H+58),f'Actual native {START+i}',fill='white')
    panel.save(a.out/'native-aaf-source-handle-panel.png');proof={'engine_sha256':file_sha(a.engine),'reviewed_w41_project_sha256':a.project_sha256,'native_picture_words':sum(r['rgba_words'] for r in metrics),'picture':metrics,'pcm_unchanged':pcm0,'actual_movie_batch':batch,'typed_refusals':negatives,'panel_sha256':file_sha(a.out/'native-aaf-source-handle-panel.png')};(a.out/'proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof,indent=2))
if __name__=='__main__':main()

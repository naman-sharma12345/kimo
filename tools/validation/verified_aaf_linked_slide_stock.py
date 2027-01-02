"""Real stock/native AAF linked three-shot slide. Full independent ordinal and sample oracle."""
import argparse,base64,hashlib,json,os,shutil
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw
from verified_aaf_picture_dissolve import pcm_data,verify_mix
from managed_native_vfr_highbit import oracle_native,native,P422
from managed_native_vfr_stock import expected
from verified_vfr_stock import Kimo,file_sha
from verified_foreign_aaf_av_stock import image,reject,W,H,N,APF,START,COUNT
PLAN='plan_verified_aaf_linked_slide';APPLY='apply_verified_aaf_linked_slide'
def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for k in ('engine','out','reviewed-w41-package'):ap.add_argument('--'+k,type=Path,required=True)
    ap.add_argument('--project-sha256',required=True);a=ap.parse_args()
    a.out=a.out.resolve();a.out.mkdir(parents=True,exist_ok=False);work=a.out/'reviewed-copy';shutil.copytree(a.reviewed_w41_package,work)
    p=work/'project.kimo';assert file_sha(p)==a.project_sha256
    d=json.loads(p.read_text());binding=next(iter(d['editorial']['verified_external_aaf'].values()))
    vids=[m for m in binding['source_members'] if m['kind']=='picture'];snd=[m for m in binding['source_members'] if m['kind']=='sound']
    for id,pin in d['editorial']['pinned_media'].items():
        f=work/d['assets'][id]['path'];assert file_sha(f)==pin['sha256'] and f.stat().st_size==pin['bytes']
    actual=[]
    for v in vids:
        b=native(work/d['assets'][v['asset_id']]['path'],P422);words=W*H*4;assert len(b)==N*words
        fs=[b[i*words:(i+1)*words] for i in range(N)]
        assert [hashlib.sha256(x).hexdigest() for x in fs]==d['editorial']['original_vfr'][v['asset_id']]['native_10bit_yuv_frame_sha256']
        actual.append([expected(oracle_native(x,P422,W,H),0) for x in fs])
    q=[pcm_data(work/d['assets'][m['asset_id']]['path']) for m in snd]
    def oracle(delta,split):
        vl=[(6,10+delta,0,2),(10+delta,14+delta,1,5),(14+delta,16,0,10+delta)]
        a1,a2=(113,-71) if split else (0,0)
        al=[(6*APF,(10+delta)*APF+a1,0,3857),((10+delta)*APF+a1,(14+delta)*APF+a2,1,7773+a1),((14+delta)*APF+a2,16*APF,0,15367+a2+delta*APF)]
        f=[np.zeros((H,W,4),np.float32) for _ in range(COUNT)];mix=np.zeros((COUNT*APF,2),np.int32)
        for start,end,asset,src in vl:f[start-START:end-START]=actual[asset][src:src+end-start]
        for start,end,asset,src in al:mix[start-START*APF:end-START*APF]=q[asset][src:src+end-start]
        return f,mix,vl,al
    completed={};negatives={};pictures={}
    with Kimo(str(a.engine.resolve())) as k:
        k.call('load_project',path=str(p));init=k.call('get_project')
        groups=sorted(init['editorial']['av_links'].items(),key=lambda item:item[1]['members'][0]['start'])
        ids=[gid for gid,_ in groups];assert len(ids)==3
        left,mid,right=ids;args=dict(left_group_id=left,middle_group_id=mid,right_group_id=right,delta_frames=1)
        k.call('edit_linked_av',group_id=left,kind='trim_tail',delta_frames=1)
        aligned=k.call('get_project')
        def prove(label,delta,split):
            f,mix,vl,al=oracle(delta,split);folder=a.out/label
            k.call('export_scene_linear_exr_sequence',dest_dir=str(folder),start_frame=START,frame_count=COUNT,alpha_mode='straight')
            metrics=[];thumbs=[]
            for i,w in enumerate(f):
                r,thumb=image(folder/f'frame_{START+i:08d}.exr',w);metrics.append(r);thumbs.append(thumb)
            sound=verify_mix(k,mix)
            completed[label]=dict(picture_words=sum(x['rgba_words'] for x in metrics),picture_hashes=[x['sha256'] for x in metrics],pcm=sound,picture_windows=vl,pcm_windows=al)
            pictures[label]=thumbs
        prove('aligned-before',0,False)
        plan=k.call(PLAN,**args)
        negatives['stale-plan']=reject(k,APPLY,'stale',**args,expected_plan_sha256='0'*64)
        negatives['zero-duration']=reject(k,PLAN,None,**{**args,'delta_frames':2})
        track=groups[0][1]['members'][0]['track_id'];k.call('set_track',track_id=track,locked=True)
        negatives['locked-track']=reject(k,PLAN,'locked',**args);k.call('set_track',track_id=track,locked=False)
        # Actual hidden handle shortage: right now has three nominal frames,
        # so +2 would leave it present; outgoing source extends past inventory.
        k.call('edit_linked_av',group_id=right,kind='slip',delta_frames=-1)
        k.call('edit_linked_av',group_id=right,kind='trim_tail',delta_frames=1)
        k.call('edit_linked_av',group_id=left,kind='slip',delta_frames=5)
        negatives['physical-handle']=reject(k,PLAN,'handles',**{**args,'delta_frames':2})
        for _ in range(3):k.call('undo')
        assert k.call('get_project')['editorial']['av_links']==aligned['editorial']['av_links']
        plan=k.call(PLAN,**args);k.call(APPLY,**args,expected_plan_sha256=plan['plan_sha256'])
        prove('aligned-slide',1,False);k.call('undo');prove('aligned-undo',0,False)
        # Explicit independently reviewed J/L sample edits at both joins.
        for l,r,n in ((left,mid,113),(mid,right,-71)):
            req=dict(left_group_id=l,right_group_id=r,delta_samples=n);pre=k.call('plan_linked_sound_roll',**req);k.call('apply_linked_sound_roll',**req,expected_plan_sha256=pre['plan_sha256'])
        split=k.call('get_project');prove('split-before',0,True)
        plan=k.call(PLAN,**args);k.call(APPLY,**args,expected_plan_sha256=plan['plan_sha256'])
        after=k.call('get_project');assert set(after['editorial']['av_links'])==set(split['editorial']['av_links'])
        prove('split-slide',1,True)
        k.call('undo');assert k.call('get_project')['editorial']['av_links']==split['editorial']['av_links'];prove('split-undo',0,True)
        k.call('redo');prove('split-redo',1,True)
        k.call('save_project',path=str(p));k.call('load_project',path=str(p));prove('split-reload',1,True)
        coll=a.out/'collected';r=k.call('collect_verified_original_media',dest_dir=str(coll));assert r['verified_assets']==5
        k.call('open_verified_project_package',directory=str(coll),manifest_sha256=r['manifest_sha256']);prove('split-relocated',1,True)
        doc=json.loads((coll/'project.kimo').read_text());live=coll/doc['assets'][vids[0]['asset_id']]['path'];st=live.stat()
        with live.open('r+b') as f:f.seek(100);orig=f.read(1);f.seek(100);f.write(bytes([orig[0]^1]))
        os.utime(live,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:negatives['stale-physical-source']=reject(k,PLAN,None,**{**args,'delta_frames':-1})
        finally:
            with live.open('r+b') as f:f.seek(100);f.write(orig)
            os.utime(live,ns=(st.st_atime_ns,st.st_mtime_ns))
        # Bidirectional source math on the admitted split-cut state.
        req={**args,'delta_frames':-2};plan=k.call(PLAN,**req);k.call(APPLY,**req,expected_plan_sha256=plan['plan_sha256']);prove('split-slide-left',-1,True)
    panel=Image.new('RGB',(W*4,H*2+72),(18,25,33));dr=ImageDraw.Draw(panel)
    dr.text((12,12),'Native linked AAF slide | complete middle source window and sample-exact J/L offsets retained',fill='white')
    for j,i in enumerate((9,10,14,15)):
        panel.paste(pictures['split-before'][i-START],(W*j,30));panel.paste(pictures['split-slide'][i-START],(W*j,H+52));dr.text((W*j+6,H+33),f'Before record {i}',fill='white');dr.text((W*j+6,2*H+55),f'After record {i}',fill='white')
    panel.save(a.out/'native-linked-slide-panel.png')
    receipt=dict(engine_sha256=file_sha(a.engine),reviewed_w41_project_sha256=a.project_sha256,actual_workflows=completed,typed_refusals=negatives,panel_sha256=file_sha(a.out/'native-linked-slide-panel.png'))
    (a.out/'proof.json').write_text(json.dumps(receipt,indent=2)+'\n');print(json.dumps(receipt,indent=2))
if __name__=='__main__':main()

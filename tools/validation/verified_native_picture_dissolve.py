"""Actual independently authored foreign 25fps source-handle dissolve.
Uses licensed stock/coded technical controls and exact PCM24 nonmusical samples.
No rendered input was authored by Kimo. All expected picture words come from
independent full native YUV codes and the signed BT.1886 display-relative oracle.
"""
import argparse,base64,hashlib,json,os,subprocess,shutil
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw
from verified_foreign_op1a_stock import make,oracle,iu,refuse,run,ff,W,H,VC3,FEED,APF,TC,tools,wav,digest
from verified_vfr_stock import Kimo,file_sha

START=7;N=12;CUT=START+6;B=A=2
ORDER=[0,1,2,0,3,1,0,2,3,0,1,2]

def make_source(a,out):
    inp=out/'independent-four-source';inp.mkdir();_,_,_,_,_,_=make(a,inp)
    units=(inp/'independent-picture.dnx').read_bytes();assert len(units)==4*VC3
    coded=out/'twelve-independent-units.dnx';coded.write_bytes(b''.join(units[i*VC3:(i+1)*VC3] for i in ORDER))
    t=np.arange(N*APF,dtype=np.int64)
    q=np.stack([(t*104729+137)%(2**21)-2**20,(t*17389+7907)%(2**21)-2**20],axis=1)
    u=q.astype(np.uint32);packed=np.stack([u&255,(u>>8)&255,(u>>16)&255],axis=-1).astype('u1')
    audio=out/'twelve-independent-pcm.wav';wav(audio,packed)
    mxf=out/'independent-handles.mxf'
    run([a.bmx_writer,'--log-level','2','-t','op1a','-o',mxf,'-f','25','-y',TC,'--clip','Independent picture handle fixture','--track-map','mono','--track-mca-labels','smpte',inp/'speaker-map.txt','-a','16:9','--signal-std','st274','--frame-layout','fullframe','--transfer-ch','bt709','--coding-eq','bt709','--color-prim','bt709','--color-siting','cositing','--black-level','64','--white-level','940','--color-range','897','--vc3_1080p_1235',coded,'--wave',audio])
    raw=ff(a,mxf,'-map','0:v:0','-an','-pix_fmt','yuv422p10le','-threads:v','2','-f','rawvideo','-');assert len(raw)==N*FEED
    for i in range(2):assert ff(a,mxf,'-map',f'0:a:{i}','-vn','-c:a','pcm_s24le','-f','s24le','-')==packed[:,i,:].tobytes()
    return mxf,raw,q

def image(path):
    with OpenEXR.File(str(path),separate_channels=True) as f:return np.stack([f.channels()[c].pixels.copy() for c in 'RGBA'],-1)

def thumb(rgb):
    p=Image.fromarray((np.clip(rgb[...,:3],0,1)**(1/2.4)*255+.5).astype('u1'));p.thumbnail((320,180));return p

def pcm(k,expected):
    v=k.call('read_samples',target='mix',start=START/25,end=(START+N)/25,channels='all',stage='post_mix',format='base64_f32le',max_samples=len(expected))
    got=np.frombuffer(base64.b64decode(v['data']),'<f4').reshape(2,-1);want=(expected.T.astype(np.float64)/8388608).astype('<f4');np.testing.assert_array_equal(got.view("<u4"),want.view("<u4"));return {'words':int(got.size),'sha256':digest(got.tobytes())}

def expected_blend(left,right,w):
    if w==0:return left
    # Keep complete independent F64 arithmetic, but bound temporary allocations
    # to 64 scanlines so large stock frames do not dominate build-host memory.
    result=np.empty_like(left)
    for j in range(0,left.shape[0],64):
        result[j:j+64]=(left[j:j+64].astype(np.float64)*(1-w)+right[j:j+64].astype(np.float64)*w).astype('<f4')
    return result

def frame(k,out,n):
    path=out/'render.exr';k.call('render_float_exr',time=n/25,path=str(path));return image(path)

def cmp(got,want):
    np.testing.assert_array_equal(got.view("<u4"),want.view("<u4"));return {'words':int(got.size),'sha256':digest(got.tobytes())}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ('engine','out','mount','speed','bmx-writer','bmx-reader','ffmpeg'):ap.add_argument('--'+key,type=Path,required=True)
    ap.add_argument('--prior-engine',type=Path)
    ap.add_argument('--reviewed-fixture',type=Path)
    ap.add_argument('--fixture-sha256')
    a=ap.parse_args();
    for k,v in vars(a).items():
        if isinstance(v,Path):setattr(a,k,v.resolve())
    a.out.mkdir(parents=True,exist_ok=False);tools(a)
    if a.reviewed_fixture:
        # Optional exact independently authored prior proof source, never a path/name guess.
        assert a.fixture_sha256 and file_sha(a.reviewed_fixture)==a.fixture_sha256
        mxf=a.out/'independent-handles.mxf';shutil.copyfile(a.reviewed_fixture,mxf);assert file_sha(mxf)==a.fixture_sha256
        raw=ff(a,mxf,'-map','0:v:0','-an','-pix_fmt','yuv422p10le','-threads:v','2','-f','rawvideo','-');assert len(raw)==N*FEED
        t=np.arange(N*APF,dtype=np.int64);q=np.stack([(t*104729+137)%(2**21)-2**20,(t*17389+7907)%(2**21)-2**20],axis=1)
        u=q.astype(np.uint32);packed=np.stack([u&255,(u>>8)&255,(u>>16)&255],axis=-1).astype('u1')
        for i in range(2):assert ff(a,mxf,'-map',f'0:a:{i}','-vn','-c:a','pcm_s24le','-f','s24le','-')==packed[:,i,:].tobytes()
        print('Exact previously independently authored fixture and full PCM source verified',flush=True)
    else:
        mxf,raw,q=make_source(a,a.out);print('Actual independent 12-unit broadcast source and complete PCM authored',flush=True)
    dest=a.out/'editable';no=[];obs=[]
    expected_pcm=np.concatenate([q[:6*APF],q[4*APF:10*APF]])
    with Kimo(str(a.engine)) as k:
        args=iu(dest,mxf);args['record_start_frame']=START
        k.call('ingest_verified_foreign_op1a_source',**args)
        manifest=json.loads((dest/'manifest.json').read_text());edit=manifest['editable'];gid=edit['link']['group_id'];project=dest/'project.kimo'
        k.call('load_project',path=str(project));sp=k.call('split_linked_av',group_id=gid,cut_frame=CUT);print('Actual linked split passed',flush=True)
        rg=sp['right_group_id'];k.call('edit_linked_av',group_id=rg,kind='slip',delta_frames=-2)
        p0=k.call('get_project');track=next(t for t in p0['tracks'] if t['id']==edit['picture_track_id']);left,right=[c['id'] for c in track['clips']]
        args=dict(left_clip_id=left,right_clip_id=right,before_frames=B,after_frames=A)
        before_audio=pcm(k,expected_pcm);normal={};print('Nominal source slip and full linked PCM matched',flush=True)
        for f in [CUT-B-1,CUT-B,CUT-1,CUT,CUT+1,CUT+A]:
            o=f-START if f<CUT else f-START-2;g=frame(k,a.out,f);cmp(g,oracle(raw,o));normal[f]=thumb(g);print('Nominal frame',f,'exact',flush=True)
        no.append(refuse(k,'plan_verified_picture_dissolve','handles',**{**args,'before_frames':5}))
        plan=k.call('plan_verified_picture_dissolve',**args);assert plan['record_range_half_open']==[CUT-B,CUT+A] and plan['left_source_range_half_open']==[4,8] and plan['right_source_range_half_open']==[2,6]
        no.append(refuse(k,'apply_verified_picture_dissolve','digest',**args,expected_plan_sha256='0'*64))
        k.call('apply_verified_picture_dissolve',**args,expected_plan_sha256=plan['plan_sha256']);p1=k.call('get_project')
        assert p1['tracks']==p0['tracks'] and p1['editorial']['av_links']==p0['editorial']['av_links']
        assert pcm(k,expected_pcm)==before_audio;print('Applied one reviewed transition; linked PCM unchanged',flush=True)
        thumbs=[]
        for f in range(CUT-B-1,CUT+A+1):
            at=f-(CUT-B)
            if 0<=at<B+A:
                l=oracle(raw,4+at);r=oracle(raw,2+at);w=at/(B+A);want=expected_blend(l,r,w);del l,r
            else:want=oracle(raw,f-START if f<CUT else f-START-2)
            got=frame(k,a.out,f);obs.append({'record_frame':f,**cmp(got,want)});thumbs.append(thumb(got));print('Actual transition frame',f,'exact',flush=True)
        no.append(refuse(k,'plan_verified_picture_dissolve','occupied',**args))
        fake=a.out/'invalid-whole-project.otio'; no.append(refuse(k,'export_timeline',None,path=str(fake),format='otio',track_id=edit['audio_track_id']));assert not fake.exists()
        fake2=a.out/'invalid-whole-project.aaf'; no.append(refuse(k,'export_aaf',None,path=str(fake2),format='aaf',track_id=edit['audio_track_id']));assert not fake2.exists()
        # Hidden outgoing actual source handle at ordinal 7 was not in nominal left clip.
        source=dest/'picture.kimoyuv10';st=source.stat();off=80+7*FEED+32
        with source.open('r+b') as f:f.seek(off);old=f.read(1);f.seek(off);f.write(bytes([old[0]^1]))
        os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns));prior=file_sha(a.out/'render.exr')
        try:no.append(refuse(k,'render_float_exr',None,time=(CUT+1)/25,path=str(a.out/'render.exr')));assert file_sha(a.out/'render.exr')==prior
        finally:
            with source.open('r+b') as f:f.seek(off);f.write(old)
            os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        # One transition undo restores exact original picture and dialogue; redo same blend.
        k.call('undo');assert pcm(k,expected_pcm)==before_audio;cmp(frame(k,a.out,CUT),oracle(raw,4));k.call('redo')
        w=.5;want=expected_blend(oracle(raw,6),oracle(raw,4),w);assert cmp(frame(k,a.out,CUT),want)['sha256']==obs[B+1]['sha256']
        k.call('set_track',track_id=edit['picture_track_id'],locked=True)
        no.append(refuse(k,'clear_verified_picture_dissolve','locked',right_clip_id=right))
        k.call('set_track',track_id=edit['picture_track_id'],locked=False)
        k.call('save_project',path=str(project));saved=json.loads(project.read_text());assert saved['kimo']['schema_version']==37
        if a.prior_engine:
            with Kimo(str(a.prior_engine)) as old:
                prior=old.call('get_project')
                try:old.call('load_project',path=str(project));raise AssertionError('schema37 read by old engine')
                except Exception as e:
                    assert 'schema_version 37' in str(e) and '36' in str(e),str(e)
                    assert old.call('get_project')==prior
                    no.append({'prior_reader':file_sha(a.prior_engine),'error':str(e)})
        k.call('load_project',path=str(project));cmp(frame(k,a.out,CUT),want);assert pcm(k,expected_pcm)==before_audio
        # Prove true picture stacking: a small opaque 2D overlay above the cut
        # survives both actual source blend and clear; exterior uses full source words.
        top=k.call('add_track',name='Independent overlay control')['track_id']
        k.call('add_shape',track_id=top,shape='rect',width=96,height=64,fill=[0.15,0.8,0.4],start=START/25,duration=N/25)
        over=frame(k,a.out,CUT);mask=np.ones((H,W),bool);mask[H//2-36:H//2+36,W//2-52:W//2+52]=False;interior=(slice(H//2-16,H//2+16),slice(W//2-24,W//2+24))
        cmp(over[mask],want[mask]);assert np.any(over[interior]!=want[interior])
        k.call('clear_verified_picture_dissolve',right_clip_id=right);nominal_overlay=frame(k,a.out,CUT);cmp(nominal_overlay[mask],oracle(raw,4)[mask]);cmp(over[interior],nominal_overlay[interior]);assert pcm(k,expected_pcm)==before_audio
        overlay_proof={'exterior_pixels':int(mask.sum()),'interior_pixels':32*48,'composite_sha256':digest(over.tobytes()),'nominal_overlay_sha256':digest(nominal_overlay.tobytes())}
        panel=Image.new('RGB',(320*len(thumbs),430),(15,24,32));d=ImageDraw.Draw(panel);d.text((12,10),'Actual native source-handle dissolve | nominal picture cut and linked PCM unchanged',fill='white')
        for j,(f,img) in enumerate(zip(range(CUT-B-1,CUT+A+1),thumbs)):
            panel.paste(normal[f],(j*320,32));panel.paste(img,(j*320,233));d.text((j*320+6,213),f'Nominal record {f}',fill='white');d.text((j*320+6,414),f'Actual native {f}',fill='white')
        panel.save(a.out/'native-source-handle-panel.png')
    proof={'binary_sha256':file_sha(a.engine),'source_mxf_sha256':file_sha(mxf),'actual_source_order':ORDER,'record_range':[CUT-B,CUT+A],'all_picture_words':sum(x['words'] for x in obs),'picture':obs,'audio_unchanged':before_audio,'overlay':overlay_proof,'typed_refusals':no,'panel_sha256':file_sha(a.out/'native-source-handle-panel.png')};(a.out/'proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps(proof,indent=2))
if __name__=='__main__':main()

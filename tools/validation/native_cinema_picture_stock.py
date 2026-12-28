"""Actual public cinema picture Track File native proof, complete XYZ12 codes.

Independently authored display-linear photographic stock derivatives (not new
camera latitude), plus numeric chart. OpenEXR SDK reads actual Kimo float
rasters, independent matrix/power map computes complete precompression XYZ12,
official CineCert asdcp-unwrap and direct OpenJPEG SDK 2.5.3 recover actual
codestreams and every reconstructed native code. FFmpeg's separate native
JPEG2000 decoder is independently checked; lossy rounding is measured.
"""
import argparse, hashlib, json, math, os, struct, subprocess, sys, threading, time
from pathlib import Path
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw
from verified_vfr_stock import Kimo, file_sha
from managed_vfr_creative_stock import checked_refusal
from managed_native_aperture import MT_SHA,STOCK_SHA
from managed_native_vfr_stock import REC709, settings
W,H=2048,1080
START=24
N=W*H*3*2
PROFILE="reviewed_d65_48nit_display_linear"
P3=np.array([[.680,.320],[.265,.690],[.150,.060],[.3127,.3290]])

def digest(b):return hashlib.sha256(b).hexdigest()
def canonical_words(x):return np.ascontiguousarray(x,dtype='<u2').tobytes()
def matrix(g):
    p=g[:3];w=g[3];columns=np.column_stack([p[:,0]/p[:,1],np.ones(3),(1-(p[:,0]+p[:,1]))/p[:,1]]).T
    white=np.array([w[0]/w[1],1.,(1-w[0]-w[1])/w[1]])
    return columns*np.linalg.solve(columns,white)[None,:]
def oracle(x,gamut):
    c=x[...,:3].astype(np.float64) @ matrix(REC709 if gamut==0 else P3).T
    q=4095*(c*(48./52.37))**(1/2.6)
    assert q.min()>=0 and q.max()<=4095 and np.abs(q-np.floor(q)-.5).min()>1e-10
    return np.rint(q).astype('<u2')
def stock_frame(path):
    raw=subprocess.check_output(['ffmpeg','-v','error','-nostdin','-threads','1','-i',str(path),'-an','-vf',f'scale={W}:{H}:flags=lanczos:in_range=tv:in_color_matrix=bt709:out_range=pc','-filter_threads','1','-frames:v','1','-pix_fmt','rgb48le','-threads:v','1','-f','rawvideo','-'])
    rgb=np.frombuffer(raw,'<u2').reshape(H,W,3).astype(np.float64)/65535
    rgb=np.where(rgb<.081,rgb/4.5,((rgb+.099)/1.099)**(1/.45))
    # Explicit authored SDR relative display grade. Actual project additionally
    # grades the first plate by -1 stop, independently verified below.
    a=np.ones((H,W,4),dtype='<f4');a[...,:3]=.015+.92*rgb;return a

def chart():
    y,x=np.indices((H,W));a=np.ones((H,W,4),dtype='<f4')
    a[...,0]=x/(W-1);a[...,1]=y/(H-1);a[...,2]=.125+.75*((x//128+y//90)%6)/5
    # Physical black/white and saturated primary patches, spatially exact.
    for i,colour in enumerate([(0,0,0),(1,1,1),(1,0,0),(0,1,0),(0,0,1),(.18,.18,.18)]):a[:160,i*256:(i+1)*256,:3]=colour
    return a

def fixture(path,a):
    with path.open('xb') as f:f.write(b'KIMOPX01'+struct.pack('<II',W,H));f.write(a.tobytes())
def read_native(path):
    b=path.read_bytes();assert b[:16]==b'KIMOPX01'+struct.pack('<II',W,H)
    return np.frombuffer(b[16:],'<f4').reshape(H,W,4).copy()
def fixtures(out,mount,speed):
    rows=[]
    for name,fn in [('mount',lambda:stock_frame(mount)),('speedboat',lambda:stock_frame(speed)),('chart',chart)]:
        path=out/(name+'.kimopx');a=fn();fixture(path,a);rows.append(dict(name=name,path=path,sha256=file_sha(path)))
    return rows

def setup(k,rows,gamut,grade=False):
    k.call('new_project',width=W,height=H,fps=24,render_quality='current');k.call('project_set',auto_motion_blur=0)
    k.call('set_color_pipeline',settings=settings(gamut));t=k.call('add_track')['track_id'];assets=[];clips=[]
    for i,r in enumerate(rows):
        aid=k.call('import_media',path=str(r['path']))['asset_id'];assets.append(aid)
        clips.append(k.call('add_clip',track_id=t,source_type='media',asset_id=aid,start=(START+i)/24,duration=1/24)['clip_id'])
    k.call('pin_original_media',asset_ids=assets)
    if grade:k.call('add_managed_linear_effect',clip_id=clips[0],kind='linear_grade',params={'exposure':-1.})
    return assets,clips

def ffdec(path):
    raw=subprocess.check_output(['ffmpeg','-v','error','-nostdin','-xerror','-err_detect','explode','-threads','1','-f','j2k_pipe','-c:v','jpeg2000','-i',str(path),'-frames:v','1','-pix_fmt','+xyz12le','-c:v','rawvideo','-threads:v','1','-f','rawvideo','-'])
    x=np.frombuffer(raw,'<u2').reshape(H,W,3);assert len(raw)==N and not np.any(x&15);return x>>4

def sdkdec(path,decoder):
    raw=subprocess.check_output([str(decoder),str(path)]);assert len(raw)==N
    x=np.frombuffer(raw,'<u2').reshape(H,W,3);assert x.max()<=4095;return x

def quality(a,b):
    d=a.astype(np.int32)-b;absd=np.abs(d);q=(d.astype(np.float64)**2).mean(axis=(0,1));return dict(component_rmse_codes=np.sqrt(q).tolist(),component_max_error_codes=absd.max(axis=(0,1)).tolist(),rmse_codes=float(np.sqrt(q.mean())),max_error_codes=int(absd.max()),unequal_words=int(np.count_nonzero(d)),complete_component_words=int(d.size))

def unwrap(mxf,folder,asdcp,n):
    folder.mkdir();p=subprocess.run([str(asdcp),str(mxf),str(folder/'sdk_')],capture_output=True,text=True,check=True)
    rows=sorted(folder.glob('*.j2c'));assert len(rows)==n,(p.stdout,p.stderr,list(folder.iterdir()))
    return rows

def check_cinema(codestream):
    b=codestream.read_bytes();assert b[:2]==b'\xff\x4f' and b[-2:]==b'\xff\xd9' and len(b)<=1302083
    i=2;markers={}
    while b[i:i+2]!=b'\xff\x90':
        mk=int.from_bytes(b[i:i+2],'big');n=int.from_bytes(b[i+2:i+4],'big');assert mk not in markers and n>=2;markers[mk]=b[i+4:i+2+n];i+=2+n
    siz=markers[0xff51];assert struct.unpack('>H8IH',siz[:36])==(3,W,H,0,0,W,H,0,0,3) and siz[36:]==bytes([11,1,1])*3
    assert markers[0xff52]==bytes([1,4,0,1,1,5,3,3,0,0,0x77]+[0x88]*5)
    tlm=markers[0xff55];assert tlm[:2]==bytes([0,0x50]);parts=[]
    for j in range(3):
        assert b[i:i+6]==bytes([0xff,0x90,0,10,0,0]);n=int.from_bytes(b[i+6:i+10],'big');assert 15<=n<=1041666 and b[i+10:i+14]==bytes([j,3,0xff,0x93]);assert tlm[2+5*j]==0 and int.from_bytes(tlm[3+5*j:7+5*j],'big')==n;parts.append(n);i+=n
    assert i+2==len(b);return parts

def klv_payload(buf,key):
    target=bytes.fromhex(key);i=0;found=[]
    while i<len(buf):
        k=buf[i:i+16];i+=16;n=buf[i];i+=1
        if n&128:
            q=n&127;n=int.from_bytes(buf[i:i+q],'big');i+=q
        assert i+n<=len(buf)
        if k==target:found.append((i,n))
        i+=n
    assert i==len(buf) and len(found)==1
    return found[0]

def render_actual(k,path,i,fixture,gamut,grade):
    k.call('render_float_exr',time=(START+i)/24,path=str(path))
    with OpenEXR.File(str(path),separate_channels=True) as f:
        ch=f.channels();assert set(ch)==set('RGBA');assert all(v.pixels.dtype==np.float32 for v in ch.values());actual=np.stack([ch[c].pixels.copy() for c in 'RGBA'],axis=-1)
    expected=read_native(fixture)
    if grade:expected[...,:3]*=np.float32(.5)
    err=np.abs(actual.astype(np.float64)-expected)
    assert np.array_equal(actual,expected),(float(err.max()),np.count_nonzero(err))
    path.unlink() # Complete SDK values and exact hashes retained, no duplicate huge EXR.
    return actual

def native_run(engine,out,rows,gamut,decoder,asdcp,grade=False,negative=False,require_snapshot=True):
    out.mkdir();result={}
    with Kimo(str(engine)) as k:
        assets,clips=setup(k,rows,gamut,grade)
        before=k.call('get_project')
        args=dict(dest_dir=str(out/'track'),input_profile=PROFILE,start_frame=START,frame_count=len(rows))
        r=k.call('export_verified_cinema_picture_track',**args);assert k.call('get_project')==before
        manifest=out/'track'/'manifest.json';m=json.loads(manifest.read_text());assert r['manifest_sha256']==file_sha(manifest) and m==r['receipt'];assert m['edit_units']==len(rows) and m['edit_rate']==[24,1] and m['record_start_frame']==START and m['record_end_exclusive']==START+len(rows)
        if require_snapshot:
            assert m['original_snapshot_only_render'] is True and m['private_full_sha_original_snapshot_bytes']==sum(x['path'].stat().st_size for x in rows)
            assert {x['sha256'] for x in m['reviewed_originals']}=={x['sha256'] for x in rows}
        mxf=out/'track'/'picture.mxf';assert m['track']['file_sha256']==file_sha(mxf)
        er=k.call('extract_verified_cinema_picture_track',path=str(mxf),source_sha256=file_sha(mxf),edit_units=len(rows),dest_dir=str(out/'extract'))
        em=json.loads((out/'extract'/'manifest.json').read_text());assert er['manifest_sha256']==file_sha(out/'extract'/'manifest.json') and em['source_asset_uuid']==m['asset_uuid'] and em['source_track']==m['track']
        sdk_rows=unwrap(mxf,out/'sdk-unwrapped',asdcp,len(rows));results=[]
        for i,(row,sdk_file,e,f) in enumerate(zip(m['frames'],sdk_rows,em['frames'],rows,strict=True)):
            j2c=out/'extract'/'codestreams'/f'frame_{i:06}.j2c';assert file_sha(j2c)==file_sha(sdk_file)==row['codestream_sha256']==e['codestream_sha256'] and j2c.read_bytes()==sdk_file.read_bytes()
            assert check_cinema(j2c)==row['tile_part_bytes'];assert row['record_frame']==START+i and e['record_frame'] is None and e['quality'] is None
            actual=render_actual(k,out/f'reference-{i}.exr',i,f['path'],gamut,grade and i==0);ref=oracle(actual,gamut);assert digest(canonical_words(ref))==row['reference_xyz12_u16le_sha256'];native=ffdec(j2c);external=sdkdec(j2c,decoder)
            assert digest(canonical_words(native))==row['xyz12_u16le_sha256']==e['xyz12_u16le_sha256'];ffq=quality(ref,native);oq=quality(ref,external);cross=quality(native,external)
            for key in ('component_rmse_codes','rmse_codes'):np.testing.assert_allclose(ffq[key],row['quality'][key],atol=1e-12,rtol=0)
            assert ffq['max_error_codes']==row['quality']['max_error_codes'] and ffq['component_max_error_codes']==row['quality']['component_max_error_codes'];assert max(oq['component_rmse_codes'])<=4 and oq['max_error_codes']<=64 and cross['max_error_codes']<=3
            results.append(dict(fixture=f['name'],index=i,native_codestream_sha256=file_sha(j2c),native_ffmpeg=ffq,direct_openjpeg=oq,independent_decoder_difference=cross,decoded_sdk_xyz12_sha256=digest(canonical_words(external)),complete_render_rgba_f32le_sha256=digest(actual.tobytes())))
            if gamut==0:
                # Show the actual reconstructed cinematic XYZ via inverse gamma
                # and independently inverted Rec709 matrix, display-only sRGB.
                xyz=(external.astype(np.float64)/4095)**2.6*(52.37/48.)
                rgb=(xyz@np.linalg.inv(matrix(REC709)).T).clip(0,1)
                rgb=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)
                Image.fromarray(np.rint(rgb*255).astype('u1')).resize((512,270)).save(out/f'actual-xyz-{i}.png')
        result.update(track=m,frames=results,extraction=em)
        if negative:
            refusals=result['refusals']={}
            def reject(name,reason,**change):
                p=out/name;a=dict(args,dest_dir=str(p));a.update(change);refusals[name]=checked_refusal(k,'export_verified_cinema_picture_track',reason,**a);assert not p.exists() or p==out/'track'
            reject('gap','opaque',start_frame=START-1,frame_count=1)
            reject('tight_quality','quality exceeds',start_frame=START+len(rows)-1,frame_count=1,max_component_rmse_codes=.01,max_error_codes=1)
            reject('tiny_work','work byte budget',max_work_mib=64)
            if require_snapshot:reject('snapshot_budget','snapshot bytes exceed',max_work_mib=180)
            saved=out/'reviewed.kimo';k.call('save_project',path=str(saved));old_sha=file_sha(mxf)
            reject('occupied','already exists',dest_dir=str(out/'track'));assert file_sha(mxf)==old_sha
            k.call('unpin_original_media',asset_ids=[assets[0]]);reject('unpinned','fully content pinned');k.call('load_project',path=str(saved))
            original=rows[0]['path'];stat=original.stat()
            with original.open('r+b') as f:f.seek(-1,2);b=f.read(1);f.seek(-1,2);f.write(bytes([b[0]^1]))
            os.utime(original,ns=(stat.st_atime_ns,stat.st_mtime_ns))
            try:reject('same_stat_original','content identity')
            finally:
                with original.open('r+b') as f:f.seek(-1,2);f.write(b)
                os.utime(original,ns=(stat.st_atime_ns,stat.st_mtime_ns))
            k.call('load_project',path=str(saved));k.call('project_set',fps=25);reject('wrong_record_rate','24/1');k.call('load_project',path=str(saved))
            k.call('add_managed_linear_effect',clip_id=clips[-1],kind='linear_grade',params={'exposure':8.});reject('out_of_display','0..1',start_frame=START+len(rows)-1,frame_count=1);k.call('load_project',path=str(saved))
            bad=out/'tampered.mxf';d=bytearray(mxf.read_bytes());d[-1]^=1;bad.write_bytes(d)
            refusals['source_mxf_digest']=checked_refusal(k,'extract_verified_cinema_picture_track','content identity',path=str(bad),source_sha256=old_sha,edit_units=len(rows),dest_dir=str(out/'source_mxf_digest'))
            assert not (out/'source_mxf_digest').exists() and file_sha(mxf)==old_sha
            # Forged reviewed full SHA must still fail physical XYZ layout.
            d=bytearray(mxf.read_bytes());target=bytes([0x34,1,0,16,0xd8,12,0xd9,12,0xda,12]+[0]*10);at=d.index(target);d[at+4]^=1;bad.write_bytes(d)
            refusals['physical_layout']=checked_refusal(k,'extract_verified_cinema_picture_track','XYZ12 layout',path=str(bad),source_sha256=file_sha(bad),edit_units=len(rows),dest_dir=str(out/'physical_layout'))
            assert not (out/'physical_layout').exists()
            if require_snapshot:
                # Tiny, newly reviewed malicious MXF with huge claimed footer
                # allocation cannot reach SDK read. Physical scanner rejects
                # the actual inconsistent IndexByteCount before invocation.
                d=bytearray(mxf.read_bytes());at,n=klv_payload(d,'060e2b34020501010d01020101040400');assert n==120
                d[at+40:at+48]=struct.pack('>Q',0xffffffff);bad.write_bytes(d)
                refusals['pre_sdk_huge_index_count']=checked_refusal(k,'extract_verified_cinema_picture_track','index byte count exceeds bounded physical extent before SDK',path=str(bad),source_sha256=file_sha(bad),edit_units=len(rows),dest_dir=str(out/'pre_sdk_huge_index_count'))
                assert not (out/'pre_sdk_huge_index_count').exists()
                # The numerical local tag must map to its expected UL,
                # even if both altered file and its caller SHA agree.
                d=bytearray(mxf.read_bytes());at,n=klv_payload(d,'060e2b34020501010d01020101050100');v=d[at:at+n];cnt,entry=struct.unpack('>II',v[:8]);assert entry==18
                j=next(j for j in range(cnt) if v[8+j*18:10+j*18]==bytes.fromhex('3f0b'));assert v[10+j*18:26+j*18]==bytes.fromhex('060e2b34010101050530040600000000')
                d[at+25+j*18]^=1;bad.write_bytes(d)
                refusals['contradictory_primer']=checked_refusal(k,'extract_verified_cinema_picture_track','primer mapping differs for 3f0b',path=str(bad),source_sha256=file_sha(bad),edit_units=len(rows),dest_dir=str(out/'contradictory_primer'))
                assert not (out/'contradictory_primer').exists()
                # Replace only our independently authored fixture leaf, never
                # the real stock original. Verify no unbounded open of a FIFO
                # or a now-oversized regular source occurs.
                stt=original.stat()
                with original.open('ab') as f:f.write(b'X')
                os.utime(original,ns=(stt.st_atime_ns,stt.st_mtime_ns))
                try:reject('oversized_original','byte extent outside cap')
                finally:
                    with original.open('r+b') as f:f.truncate(stt.st_size)
                    os.utime(original,ns=(stt.st_atime_ns,stt.st_mtime_ns))
                if hasattr(os,'mkfifo'):
                    offline=original.with_suffix('.offline');original.rename(offline)
                    try:
                        os.mkfifo(original)
                        reject('nonregular_fifo_original','regular nonsymlink file')
                        original.unlink();original.symlink_to(offline)
                        reject('symlink_original','regular nonsymlink file')
                    finally:
                        if original.exists() or original.is_symlink():original.unlink()
                        offline.rename(original)
                assert file_sha(original)==rows[0]['sha256']
            # Real competing destination created after native staging begins;
            # the atomic no-replace publish must leave its sentinel untouched.
            competitor=out/'race-destination';errors=[]
            def competing_export():
                try: errors.append(checked_refusal(k,'export_verified_cinema_picture_track','publish new verified directory without overwrite',**dict(args,dest_dir=str(competitor),frame_count=1)))
                except BaseException as e:errors.append(e)
            t=threading.Thread(target=competing_export);t.start();deadline=time.monotonic()+60
            while time.monotonic()<deadline and t.is_alive() and not list(out.glob('.kimo-cinema-picture-*')):time.sleep(.01)
            assert t.is_alive() and list(out.glob('.kimo-cinema-picture-*'))
            competitor.mkdir();(competitor/'sentinel.txt').write_text('competing destination must survive')
            t.join(300);assert not t.is_alive() and len(errors)==1 and isinstance(errors[0],dict),errors
            assert list(competitor.iterdir())==[competitor/'sentinel.txt'] and (competitor/'sentinel.txt').read_text()=='competing destination must survive'
            assert not list(out.glob('.kimo-cinema-picture-*'))
            refusals['competing_destination']=errors[0]
            if require_snapshot:
                # Actual source mutation after the private snapshot is fully
                # copied and verified and the native codec stage is active.
                race=out/'mutated-during-snapshot-render';errors=[]
                def snapshot_race_export():
                    try:errors.append(checked_refusal(k,'export_verified_cinema_picture_track','content identity',**dict(args,dest_dir=str(race),frame_count=1)))
                    except BaseException as e:errors.append(e)
                t=threading.Thread(target=snapshot_race_export);t.start();deadline=time.monotonic()+90;staged=[]
                while time.monotonic()<deadline and t.is_alive():
                    staged=[p for p in out.glob('.kimo-cinema-picture-*') if (p/'picture-bridge').exists() and (p/'original-snapshots'/'source_000000.kimopx').exists()]
                    if staged:break
                    time.sleep(.01)
                assert t.is_alive() and len(staged)==1
                snap=staged[0]/'original-snapshots'/'source_000000.kimopx';assert file_sha(snap)==rows[0]['sha256']
                stt=original.stat()
                with original.open('r+b') as f:f.seek(-1,2);b=f.read(1);f.seek(-1,2);f.write(bytes([b[0]^1]))
                os.utime(original,ns=(stt.st_atime_ns,stt.st_mtime_ns))
                try:
                    assert file_sha(snap)==rows[0]['sha256'] and file_sha(original)!=rows[0]['sha256']
                    t.join(300);assert not t.is_alive() and len(errors)==1 and isinstance(errors[0],dict),errors
                    assert not race.exists() and not list(out.glob('.kimo-cinema-picture-*'))
                finally:
                    with original.open('r+b') as f:f.seek(-1,2);f.write(b)
                    os.utime(original,ns=(stt.st_atime_ns,stt.st_mtime_ns))
                refusals['same_stat_source_changed_during_private_snapshot_render']=errors[0]
    return result

def panel(out):
    p=Image.new('RGB',(1024,590),(18,21,26));d=ImageDraw.Draw(p)
    for i,name in enumerate(['Mount Hood (CC0), native -1 stop','Speedboat (CC0), authored display grade','Numeric 2K XYZ12 chart']):
        im=Image.open(out/'rec709'/f'actual-xyz-{i}.png');x=(i%2)*512;y=(i//2)*288;p.paste(im,(x,y));d.text((x+5,y+272),name,fill='white')
    d.text((518,308),'Actual native picture MXF',fill='white');d.text((518,326),'CineCert SDK exact J2C extraction',fill='white');d.text((518,344),'Direct OpenJPEG decoded XYZ12 -> display-only sRGB',fill='white');d.text((518,362),'Lossy 2K/24 qualified native profile, not full DCP',fill='white')
    p.save(out/'native-cinema-picture-panel.png')

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for name in ['engine','bridge','decoder','asdcp-unwrap','mount','speedboat','out']:
        ap.add_argument('--'+name,type=Path,required=name in ('mount','speedboat','out'))
    ap.add_argument('--fixtures-only',action='store_true');ap.add_argument('--rec709-only',action='store_true');ap.add_argument('--fixture-dir',type=Path);a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    mount,speed=a.mount.resolve(),a.speedboat.resolve();assert file_sha(mount)==MT_SHA and file_sha(speed)==STOCK_SHA
    if a.fixture_dir:
        x=json.loads((a.fixture_dir.resolve()/'fixtures.json').read_text());rows=[dict(r,path=Path(r['path'])) for r in x]
        for r in rows:assert file_sha(r['path'])==r['sha256']
    else:
        rows=fixtures(out,mount,speed)
        (out/'fixtures.json').write_text(json.dumps([{**r,'path':str(r['path'])} for r in rows],indent=2)+'\n')
    result={'stock_credit':'Mount Hood (Pastelitodepapa), speedboat (bellergy), CC0; authored display-grade 2K derivatives, no new acquired camera resolution or HDR latitude','openexr_sdk':OpenEXR.__version__,'fixtures':[{**r,'path':str(r['path'])} for r in rows]}
    if not a.fixtures_only:
        assert a.engine and a.bridge and a.decoder and a.asdcp_unwrap
        engine,bridge,decoder,asdcp=(x.resolve() for x in (a.engine,a.bridge,a.decoder,a.asdcp_unwrap));ff=Path('/usr/bin/ffmpeg').resolve()
        os.environ.update(KIMO_ASDCP_PICTURE_BRIDGE=str(bridge),KIMO_ASDCP_PICTURE_BRIDGE_SHA256=file_sha(bridge),KIMO_CINEMA_FFMPEG=str(ff),KIMO_CINEMA_FFMPEG_SHA256=file_sha(ff))
        result.update(engine_sha256=file_sha(engine),bridge_sha256=file_sha(bridge),direct_openjpeg_decoder_sha256=file_sha(decoder),asdcp_unwrap_sha256=file_sha(asdcp),ffmpeg_sha256=file_sha(ff))
        result['rec709']=native_run(engine,out/'rec709',rows,0,decoder,asdcp,grade=True,negative=True,require_snapshot=not a.rec709_only)
        if not a.rec709_only:result['p3d65']=native_run(engine,out/'p3d65',rows[-1:],2,decoder,asdcp)
        panel(out)
    f=out/'proof.json';f.write_text(json.dumps(result,indent=2)+'\n');print('native cinema picture proof SHA256',file_sha(f),flush=True)
if __name__=='__main__':main()

#!/usr/bin/env python3
"""Real CC0 textures, controlled independently moving display and holdout.

Actual native sealed plane measurement + area-filtered projective insert
composited inside exact visible texel footprints. Independent full-pixel
projective convex clipping/area subtraction oracle on every actual EXR.
Neither the camera motion nor the foreground geometry is inferred from
natural capture: both fixture translations and authored paths are known.
"""
import argparse,copy,hashlib,json,os,shutil,struct,sys,time
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from multi_plane_roto_stock_proof import W,H,FPS,STRICT,SHIFTS_BG,SHIFTS_FG,FX0,FX1,FY0,FY1,stock_rgb,apply_h,render,display
from planar_donor_stock_proof import ffmpeg,encode,mask,translate,setup,sha
from multi_backing_stock_proof import PROVENANCE
SCREEN=np.array([[45.25,34.5],[179.75,44.25],[166.75,151.25],[39.25,141.5]],np.float64)
OCC=np.array([[FX0,FY0],[FX1,FY0],[FX1,FY1],[FX0,FY1]],np.float64)
ROLES=('screen','occluder');ROIS={'screen':[20,18,300,166],'occluder':[FX0-2,FY0-2,FX1+2,FY1+2]}
TW,TH=256,224


def homography(a,b):
    # Independent 8x8 linear solve, h33=1, never the engine's pin solver.
    rows=[];r=[]
    for (x,y),(u,v) in zip(a,b):rows.extend([[x,y,1,0,0,0,-u*x,-u*y],[0,0,0,x,y,1,-v*x,-v*y]]);r.extend([u,v])
    return np.r_[np.linalg.solve(np.asarray(rows,dtype=np.float64),np.array(r)),1.].reshape(3,3)


def mask_inside(polygon):
    y,x=np.mgrid[:H,:W];x=x+.5;y=y+.5;ok=np.ones((H,W),bool)
    for i,u in enumerate(polygon):e=polygon[(i+1)%len(polygon)]-u;ok&=e[0]*(y-u[1])-e[1]*(x-u[0])>=0
    return ok


def write_texture(path,img):
    arr=np.asarray(img,dtype='<f4');h,w=arr.shape[:2];assert arr.shape==(h,w,4) and np.all(np.isfinite(arr));path.write_bytes(b'KIMOPX01'+struct.pack('<II',w,h)+arr.tobytes());return sha(path)


def prepare(stock,out):
    out.mkdir(parents=True,exist_ok=False);bg=stock_rgb(stock/'speedboat.webm');fg=stock_rgb(stock/'mthood.webm');
    # Real-pixel textured display physically authored inside background
    # plane before independent motion. A larger dark border remains a
    # separate part of host, while the foreground patch actually covers it.
    center=SCREEN.mean(axis=0);outer=center+1.10*(SCREEN-center);border=mask_inside(outer);inside=mask_inside(SCREEN);bg[border]=[3400,4900,6900]
    yy,xx=np.mgrid[:H,:W];pts=np.column_stack([(xx[inside]+.5),(yy[inside]+.5),np.ones(int(inside.sum()))]);uv=pts@np.linalg.inv(homography([[0,0],[1,0],[1,1],[0,1]],SCREEN)).T;uv=uv[:,:2]/uv[:,2,None]
    orig=stock_rgb(stock/'mthood.webm');v=orig[np.minimum(H-1,np.maximum(0,(uv[:,1]*H).astype(int))),np.minimum(W-1,np.maximum(0,(uv[:,0]*W).astype(int)))];bg[inside]=np.uint16(np.clip(v.astype(np.float32)*.50+2500,0,65535))
    patch=fg[FY0:FY1,FX0:FX1].copy();frames=[];masks={k:[] for k in ROLES}
    for i,((bx,by),(fx,fy)) in enumerate(zip(SHIFTS_BG,SHIFTS_FG)):
        f=translate(bg,bx,by,0);f[FY0+fy:FY1+fy,FX0+fx:FX1+fx]=patch;frames.append(f)
        back=translate(np.ones((H,W),bool),bx,by,False);back[FY0+fy-2:FY1+fy+2,FX0+fx-2:FX1+fx+2]=False
        fore=np.zeros((H,W),bool);fore[FY0+fy+2:FY1+fy-2,FX0+fx+2:FX1+fx-2]=True
        for name,bits in [('screen',back),('occluder',fore)]:masks[name].append({'frame':i,'visibility':mask(out/f'{name}-{i}.kimopx',bits)})
    path=out/'controlled-two-plane-display.mkv';encode(path,frames)
    # Actual second stock texture, authored high-contrast lettering makes
    # texel/occlusion alignment easy to inspect. No generated hidden content.
    raw=ffmpeg(['-threads','1','-ss','3','-i',stock/'speedboat.webm','-vf',f'scale={TW}:{TH}:force_original_aspect_ratio=increase:flags=lanczos,crop={TW}:{TH}','-frames:v','1','-an','-pix_fmt','rgb48le','-f','rawvideo','pipe:1']);rgb=np.frombuffer(raw,dtype='<u2').reshape(TH,TW,3).astype(np.float32)/np.float32(65535)
    title=Image.new('L',(TW,TH));td=ImageDraw.Draw(title);td.rectangle((0,0,TW,42),fill=190);td.text((12,5),'KIMO',font=ImageFont.load_default(size=27),fill=255);td.text((12,TH-26),'OCEAN / FIELD UNIT',font=ImageFont.load_default(size=13),fill=255);a=np.asarray(title,dtype=np.float32)/255.;rgb=rgb*(1-a[:,:,None])+np.array([.86,.95,1.05],np.float32)*a[:,:,None];tex=np.concatenate([rgb,np.ones((TH,TW,1),np.float32)],axis=2);texture=out/'reviewed-insert.kimopx';write_texture(texture,tex)
    evidence={'source_sha256':sha(path),'texture_sha256':sha(texture),'original_stock_provenance':PROVENANCE,'masks':masks,'screen_reference':SCREEN.tolist(),'holdout_reference':OCC.tolist(),'known_background_shifts':SHIFTS_BG,'known_foreground_shifts':SHIFTS_FG,'scope':'Actual CC0 stock RGB16 textures; authored moving display and independently moving convex foreground panel. The insert texture is a different actual stock frame plus explicit title.'};(out/'prepared.json').write_text(json.dumps(evidence,indent=2)+'\n');return path,masks,texture,tex,evidence


def roi(name):x0,y0,x1,y1=ROIS[name];return [x0/W,y0/H,x1/W,y0/H,x1/W,y1/H,x0/W,y1/H]
def track(c,path,masks):
    clip=setup(c,path,4);asset=next(iter(c('get_project')['assets']));c('pin_original_media',asset_ids=[asset]);batch={'clip_id':clip,'expect_source_sha256':sha(path),'start':0,'end':3,'planes':[{'id':name,'roi':roi(name),'masks':masks[name],'max_features':240,'min_distance':4.,'window':5,'levels':2,'fb_threshold_px':.12,'holdout_every':4,'min_train':12,'min_heldout':6,'min_train_hull_fraction':.05,'min_heldout_hull_fraction':.03,'max_heldout_p95_px':STRICT} for name in ROLES]};sealed=c('track_features_masked_set',**batch);assert sealed['published'] and sealed['native_decode_launches']==1;fits={};known={};planes=[]
    for j,(name,shape,shifts) in enumerate(zip(ROLES,[SCREEN,OCC],[SHIFTS_BG,SHIFTS_FG])):
        f=c('fit_track_homography',track_id=sealed['planes'][j]['track_id'],corners=roi(name),smooth=0,f_scale_px=.05,ransac_threshold_px=.10,min_train=12,max_nfev=150);info=c('fit_info',fit_id=f['fit_id'],frames=[0,1,2,3]);assert f['summary']['fit_worst_frame_p95_px']<=STRICT;hs=[np.asarray(r['H_px']).reshape(3,3) for r in info['frames_data']];err=[float(np.max(np.linalg.norm(apply_h(Hm,shape)-(shape+shifts[i]),axis=1))) for i,Hm in enumerate(hs)];assert max(err)<.10,(name,err);known[name]={'H':[x.tolist() for x in hs],'max_known_shape_error_px':max(err),'heldout_p95':f['summary']['fit_worst_frame_p95_px']};fits[name]={'fit':f,'info':info};planes.append({'id':name,'fit_id':f['fit_id'],'points':[{'x':x/W,'y':y/H} for x,y in shape],'tolerance_px':.001})
    return clip,asset,sealed,fits,known,planes


def clip_axis(p,axis,k,side):
    if not p:return []
    out=[];a=p[-1];da=side*(a[axis]-k)
    for b in p:
        db=side*(b[axis]-k)
        if (da>=0)!=(db>=0):t=da/(da-db);out.append((a[0]+(b[0]-a[0])*t,a[1]+(b[1]-a[1])*t))
        if db>=0:out.append(b)
        a,da=b,db
    return out


def clip_poly(p,quad):
    for j,u in enumerate(quad):
        if not p:return []
        v=quad[(j+1)%len(quad)];ex,ey=v[0]-u[0],v[1]-u[1];out=[];a=p[-1];da=ex*(a[1]-u[1])-ey*(a[0]-u[0])
        for b in p:
            db=ex*(b[1]-u[1])-ey*(b[0]-u[0])
            if (da>=0)!=(db>=0):t=da/(da-db);out.append((a[0]+(b[0]-a[0])*t,a[1]+(b[1]-a[1])*t))
            if db>=0:out.append(b)
            a,da=b,db
        p=out
    return p


def area(p):
    if len(p)<3:return 0.
    x,y=p[0];return abs(sum((p[i][0]-x)*(p[i+1][1]-y)-(p[i][1]-y)*(p[i+1][0]-x) for i in range(1,len(p)-1)))*.5


def independent_frame(host,tex,screen_h,hold_h):
    # Exact projected source texel cell/pixel intersection minus independent
    # convex holdout intersection (engine instead partitions outside pieces).
    th,tw=tex.shape[:2];ys,xs=np.mgrid[0:th+1,0:tw+1];uv=np.stack([xs/tw,ys/th],axis=-1).reshape(-1,2);grid=apply_h(screen_h@homography([[0,0],[1,0],[1,1],[0,1]],SCREEN),uv).reshape(th+1,tw+1,2);occ=apply_h(hold_h,OCC).tolist();ob=(min(x for x,y in occ),min(y for x,y in occ),max(x for x,y in occ),max(y for x,y in occ));acc=np.zeros((H,W,4),np.float64)
    for ty in range(th):
        for tx in range(tw):
            q=[tuple(grid[ty,tx]),tuple(grid[ty,tx+1]),tuple(grid[ty+1,tx+1]),tuple(grid[ty+1,tx])];xl=max(0,int(np.floor(min(p[0] for p in q))));xh=min(W,int(np.ceil(max(p[0] for p in q))));yl=max(0,int(np.floor(min(p[1] for p in q))));yh=min(H,int(np.ceil(max(p[1] for p in q))));t=tex[ty,tx].astype(np.float64);prem=t[:3]*t[3]
            for y in range(yl,yh):
                for x in range(xl,xh):
                    cell=clip_axis(clip_axis(clip_axis(clip_axis(q,0,x,1),0,x+1,-1),1,y,1),1,y+1,-1);base=area(cell)
                    if base<=0:continue
                    occ_area=area(clip_poly(cell,occ)) if x<ob[2] and x+1>ob[0] and y<ob[3] and y+1>ob[1] else 0.;v=max(0.,base-occ_area)
                    if v:acc[y,x,:3]+=prem*v;acc[y,x,3]+=t[3]*v
    alpha=np.clip(acc[:,:,3],0,1);ba=(1-alpha)*host[:,:,3].astype(np.float64);oa=alpha+ba;out=host.copy();inside=alpha>1e-12;out[inside,:3]=((acc[:,:,:3]+host[:,:,:3]*ba[:,:,None])[inside]/oa[inside,None]).astype(np.float32);out[inside,3]=oa[inside].astype(np.float32)
    return out,alpha,apply_h(screen_h,SCREEN),apply_h(hold_h,OCC)


def panel(dest,sources,actual,frames,stats):
    im=Image.new('RGB',(1032,538),(14,22,31));d=ImageDraw.Draw(im);title=ImageFont.load_default(size=22);text=ImageFont.load_default(size=14);sub=ImageFont.load_default(size=16)
    d.text((16,10),'KIMO / Tracked occlusion-aware plate insert',font=title,fill='#edf5fa');d.text((16,39),'Actual native render using two measured CC0 texture planes and a separately reviewed FLOAT insert.',font=text,fill='#b7ccdc')
    for j,i in enumerate((0,3)):
        y=90+j*211;alpha,screen,occ=frames[i]
        for k,name,img in [(0,f'Original display + foreground / frame {i}',sources[i]),(1,f'Native tracked plate replacement / frame {i}',actual[i]),(2,f'Exact visible insert coverage / frame {i}',None)]:
            x=16+k*336;d.text((x,y-22),name,font=sub,fill='#e2eef4');p=display(img) if img is not None else Image.fromarray(np.repeat(np.uint8(np.rint(np.clip(alpha,0,1)*255))[:,:,None],3,axis=2))
            if k==0:
                pd=ImageDraw.Draw(p);pd.line([tuple(v) for v in np.vstack([screen,screen[:1]])],fill='#43d7ed',width=2);pd.line([tuple(v) for v in np.vstack([occ,occ[:1]])],fill='#ffcf67',width=2)
            im.paste(p,(x,y))
    d.text((16,493),f"Independent projected-area RGBA error {stats['max_measured_fit_rgba_error']:.3g} | Unchanged exterior/holdout >= {min(stats['outside_exact_pixels']):,} px/frame",font=text,fill='#a3e4d6');d.text((16,513),'Authored independent motion and occluder geometry; no claim of automatically reconstructed scene depth.',font=text,fill='#9fb5c4');im.save(dest/'comparison.png')


def run(binary,stock,out):
    path,masks,texture,tex,evidence=prepare(stock,out);sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'examples'));from mcp_client import Kimo,KimoError
    os.environ['KIMO_INLINE_IMAGES']='0';os.environ['KIMO_OBSERVE']='off';refusals={};stats={'outside_exact_pixels':[],'known_motion_corner_errors_px':{},'max_measured_fit_rgba_error':0.}
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip,asset,sealed,fits,known,planes=track(c,path,masks);stats['known_motion_corner_errors_px']={k:v['max_known_shape_error_px'] for k,v in known.items()};sources=render(c,out/'original-native');
        req={'target_clip_id':clip,'expect_source_sha256':sha(path),'planes':planes,'screen_id':'screen','texture_path':str(texture),'expect_texture_sha256':sha(texture),'texture_width':TW,'texture_height':TH,'texture_working_gamut':0,'min_heldout':6,'max_heldout_p95_px':STRICT,'include_rows':True}
        def reject(label,needle,tool,**args):
            before=c('get_project')
            try:c(tool,**args)
            except KimoError as e:assert needle in str(e),(label,str(e));assert before==c('get_project'),label;refusals[label]=str(e)
            else:raise AssertionError(label)
        bad=dict(req,expect_texture_sha256='0'*64);reject('texture_wrong_hash','texture SHA/raster verification','apply_track_fit_plate_insert',**bad)
        bad=dict(req,texture_working_gamut=1);reject('texture_wrong_gamut','working gamut','apply_track_fit_plate_insert',**bad)
        small=out/'tiny.kimopx';tiny=tex[:8,:8,:].copy();small_sha=write_texture(small,tiny);bad=dict(req,texture_path=str(small),expect_texture_sha256=small_sha,texture_width=8,texture_height=8);reject('magnification','minification-only','apply_track_fit_plate_insert',**bad)
        bad=copy.deepcopy(req);bad['planes'][0]['id']='wrong-role';bad['screen_id']='wrong-role';reject('sealed_role_mismatch','sealed role/source/profile mismatch','apply_track_fit_plate_insert',**bad)
        before=c('get_project');plan=c('apply_track_fit_plate_insert',**req);assert plan['ready'] and plan['measurement_source']['batch_id']==sealed['batch_id'] and len(plan['area_rows'])==4 and before==c('get_project');reject('stale_plan','plan_drift','apply_track_fit_plate_insert',**dict(req,dry_run=False,expect_revision=plan['revision'],expect_plan_sha256='0'*64))
        applied=c('apply_track_fit_plate_insert',**dict(req,dry_run=False,expect_revision=plan['revision'],expect_plan_sha256=plan['plan_sha256']));assert applied['applied'];actual=render(c,out/'insert-native');c('undo');undo=render(c,out/'undo-native');assert np.array_equal(undo.view(np.uint32),sources.view(np.uint32));c('redo');redo=render(c,out/'redo-native');assert np.array_equal(redo.view(np.uint32),actual.view(np.uint32))
        project=out/'plate-insert.kimo';c('save_project',path=str(project));p=json.loads(project.read_text());assert p['kimo']['schema_version']==25;v=copy.deepcopy(p);v['kimo']['schema_version']=24;bad=out/'downgraded.kimo';bad.write_text(json.dumps(v));reject('schema_downgrade','schema_version 25','load_project',path=str(bad))
        # Strict original and auxiliary texture identity is not handled by
        # either generic package profile. Do not unpin to bypass refusal.
        reject('legacy_collect_refused','content-pinned originals require verified original path transfer','collect_project',dest_dir=str(out/'bad-legacy-collect'))
        reject('verified_package_refused','external dependency','collect_verified_original_media',dest_dir=str(out/'bad-verified-package'))
        relocated_dir=out/'relocated-project';relocated_dir.mkdir();new_source=relocated_dir/path.name;new_texture=relocated_dir/texture.name
        shutil.copyfile(path,new_source);shutil.copyfile(texture,new_texture);assert sha(new_source)==sha(path) and sha(new_texture)==sha(texture)
        # Native exact original-media relink plus explicit path-only texture
        # relocation in a copied project document. Its reviewed SHA remains
        # unchanged; every subsequent actual read independently verifies it.
        paths={asset:str(new_source)};rp=c('plan_verified_media_relink',paths=paths);assert rp['verified_count']==1
        applied_relink=c('apply_verified_media_relink',paths=paths,plan_id=rp['plan_id']);assert applied_relink['relinked']==1 and c('verify_original_media')['verified']==1
        relocated_project=relocated_dir/'project.kimo';c('save_project',path=str(relocated_project));moved=json.loads(relocated_project.read_text());strings=moved['tracks'][0]['clips'][0]['effects'][0]['strings'];assert Path(strings['aux_path']).resolve()==texture;strings['aux_path']=new_texture.name;relocated_project.write_text(json.dumps(moved,indent=2)+'\n')
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;c('load_project',path=str(relocated_project));assert c('verify_original_media')['verified']==1;deps=c('list_dependencies',check_hash=True);item=next(r for r in deps['items'] if r['field'].endswith('.strings.aux_path'));relocated=Path(item['resolved']);assert relocated==new_texture and sha(relocated)==sha(texture),item;original_item=next(r for r in deps['items'] if r['field']==f'assets[{asset}].path');assert Path(original_item['resolved'])==new_source and sha(new_source)==sha(path),original_item;again=render(c,out/'relocated-native');assert np.array_equal(again.view(np.uint32),actual.view(np.uint32))
        # Change a genuine valid FLOAT sample while restoring exact size and
        # mtime; actual verified dependency read must refuse, before publish.
        data=relocated.read_bytes();changed=bytearray(data);changed[16:20]=struct.pack('<f',.123456);st=relocated.stat();relocated.write_bytes(changed);os.utime(relocated,ns=(st.st_atime_ns,st.st_mtime_ns));assert relocated.stat().st_size==st.st_size and relocated.stat().st_mtime_ns==st.st_mtime_ns
        target=out/'bad-texture-export'
        try:c('export_scene_linear_exr_sequence',dest_dir=str(target),start_frame=0,frame_count=1,alpha_mode='associated')
        except KimoError as e:assert 'texture SHA/raster verification' in str(e),str(e);assert not target.exists();refusals['same_stat_texture_change']=str(e)
        else:raise AssertionError('same-stat texture edit published output')
        finally:relocated.write_bytes(data);os.utime(relocated,ns=(st.st_atime_ns,st.st_mtime_ns))
        again=render(c,out/'restored-native');assert np.array_equal(again.view(np.uint32),actual.view(np.uint32))
    frames=[]
    for i in range(4):
        ref,alpha,screen,occ=independent_frame(sources[i],tex,np.asarray(known['screen']['H'][i]),np.asarray(known['occluder']['H'][i]));err=float(np.max(np.abs(actual[i].astype(np.float64)-ref.astype(np.float64))));stats['max_measured_fit_rgba_error']=max(stats['max_measured_fit_rgba_error'],err);assert err<2e-6,(i,err);outside=alpha<=1e-12;assert np.array_equal(actual[i][outside].view(np.uint32),sources[i][outside].view(np.uint32));stats['outside_exact_pixels'].append(int(outside.sum()));frames.append((alpha,screen,occ));print('independent native full frame',i,err,flush=True)
    stats['complete_native_rgba_words']=int(actual.size);stats['minification_max_edge_px']=max(r['max_projected_texel_edge_px'] for r in plan['area_rows']);stats['relocated_and_restored_native_words_exact']=int(actual.size*2);panel(out,sources,actual,frames,stats)
    proof={**evidence,'binary_sha256':sha(binary),'measurement_source':sealed,'fits':fits,'known':known,'plan':plan,'stats':stats,'refusals':refusals,'files_sha256':{str(p.relative_to(out)):sha(p) for p in out.rglob('*') if p.is_file()}};(out/'proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({'stats':stats,'refusals':list(refusals),'panel_sha256':sha(out/'comparison.png')},indent=2))


if __name__=='__main__':
    a=argparse.ArgumentParser(description=__doc__);a.add_argument('binary',type=Path);a.add_argument('stock',type=Path);a.add_argument('out',type=Path);p=a.parse_args();run(p.binary.resolve(),p.stock.resolve(),p.out.resolve())

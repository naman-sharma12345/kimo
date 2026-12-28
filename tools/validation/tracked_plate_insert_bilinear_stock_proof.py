#!/usr/bin/env python3
"""Actual native sealed tracked mixed-scale bilinear stock plate insert.

Uses W27's reviewed controlled two-plane CC0 moving display/holdout,
intentionally reduces the independently reviewed insert resolution along
one axis, then exercises the new opt-in inverse-projective bilinear
integral. Independent polygon clipping + symmetric seven-point triangle
integration (and separately subdivided convergence check) evaluates
direct sample-centre associated RGBA, never engine quadrature/weights.
"""
import argparse,copy,json,os,shutil,struct,sys
from pathlib import Path
os.environ.setdefault('OPENBLAS_NUM_THREADS','1')
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from tracked_plate_insert_stock_proof import prepare,track,homography,write_texture,clip_axis,clip_poly,area,SCREEN,OCC
from multi_plane_roto_stock_proof import W,H,STRICT,apply_h,render,display
from planar_donor_stock_proof import sha
TW,TH=48,180
# Independent symmetric degree-five positive rule on a triangle (Dunavant
# seven points); unlike the engine, no homogeneous denominator series or
# Duffy quadrature. Report independent four-subtriangle convergence.
BARY=np.array([[1/3]*3]+[[a if j==i else b for j in range(3)] for a,b in ((.059715871789770,.470142064105115),(.797426985353087,.101286507323456)) for i in range(3)],np.float64)
QW=np.array([.225]+[.132394152788506]*3+[.125939180544827]*3,np.float64)


def make_low_tex(tex):
    # Explicit authoring of a reviewed new source texture. Kimo does not
    # resize/infer content. Retain real stock and title; the anisotropic
    # reviewed source deliberately magnifies x while minifying y.
    low=np.stack([np.asarray(Image.fromarray(tex[:,:,i]).resize((TW,TH),Image.Resampling.LANCZOS),np.float32) for i in range(4)],axis=-1)
    low[:,:,3]=1.
    return low


def axis(n): return np.r_[0.,(np.arange(n)+.5)/n,1.]


def independent_frame(host,tex,screen_h,hold_h,refine=False):
    th,tw=tex.shape[:2];forward=screen_h@homography([[0,0],[1,0],[1,1],[0,1]],SCREEN);inv=np.linalg.inv(forward);xs,ys=np.meshgrid(axis(tw),axis(th));grid=apply_h(forward,np.stack((xs,ys),axis=-1).reshape(-1,2)).reshape(th+2,tw+2,2)
    occ=apply_h(hold_h,OCC).tolist();ob=(min(x for x,y in occ),min(y for x,y in occ),max(x for x,y in occ),max(y for x,y in occ));acc=np.zeros((H,W,4),np.float64);coverage=np.zeros((H,W),np.float64)
    assoc=tex.astype(np.float64).copy();assoc[:,:,:3]*=assoc[:,:,3,None]
    def integrate(poly):
        if len(poly)<3:return np.zeros(4,np.float64)
        p=np.asarray(poly,np.float64);tri=np.stack([np.broadcast_to(p[0],p[1:-1].shape),p[1:-1],p[2:]],axis=1)
        if refine:
            a,b,c=tri[:,0],tri[:,1],tri[:,2];ab=(a+b)*.5;bc=(b+c)*.5;ca=(c+a)*.5;tri=np.concatenate([np.stack([a,ab,ca],axis=1),np.stack([ab,b,bc],axis=1),np.stack([ca,bc,c],axis=1),np.stack([ab,bc,ca],axis=1)])
        d=tri[:,1]-tri[:,0];e=tri[:,2]-tri[:,0];ar=np.abs(d[:,0]*e[:,1]-d[:,1]*e[:,0])*.5
        p=(BARY@tri).reshape(-1,2);uv=apply_h(inv,p);a=np.clip(uv[:,0]*tw-.5,0.,tw-1);b=np.clip(uv[:,1]*th-.5,0.,th-1);ix=a.astype(np.int64);iy=b.astype(np.int64);jx=np.minimum(ix+1,tw-1);jy=np.minimum(iy+1,th-1);a=a-ix;b=b-iy
        vals=assoc[iy,ix]*(1-a)[:,None]*(1-b)[:,None]+assoc[iy,jx]*a[:,None]*(1-b)[:,None]+assoc[jy,jx]*a[:,None]*b[:,None]+assoc[jy,ix]*(1-a)[:,None]*b[:,None]
        return np.sum(vals.reshape(-1,7,4)*(ar[:,None]*QW[None,:])[:,:,None],axis=(0,1))
    for ty in range(th+1):
        for tx in range(tw+1):
            q=[tuple(grid[ty,tx]),tuple(grid[ty,tx+1]),tuple(grid[ty+1,tx+1]),tuple(grid[ty+1,tx])]
            xl=max(0,int(np.floor(min(p[0] for p in q))));xh=min(W,int(np.ceil(max(p[0] for p in q))));yl=max(0,int(np.floor(min(p[1] for p in q))));yh=min(H,int(np.ceil(max(p[1] for p in q))))
            for y in range(yl,yh):
                for x in range(xl,xh):
                    cell=clip_axis(clip_axis(clip_axis(clip_axis(q,0,x,1),0,x+1,-1),1,y,1),1,y+1,-1)
                    base=area(cell)
                    if base<=0:continue
                    oc=clip_poly(cell,occ) if x<ob[2] and x+1>ob[0] and y<ob[3] and y+1>ob[1] else []
                    v=base-area(oc)
                    if v<=1e-13:continue
                    acc[y,x]+=integrate(cell)-integrate(oc);coverage[y,x]+=v
    alpha=np.clip(acc[:,:,3],0,1);ba=(1-alpha)*host[:,:,3].astype(np.float64);oa=alpha+ba;out=host.copy();inside=alpha>1e-12;out[inside,:3]=((acc[:,:,:3]+host[:,:,:3]*ba[:,:,None])[inside]/oa[inside,None]).astype(np.float32);out[inside,3]=oa[inside].astype(np.float32)
    gx=np.linalg.norm(np.diff(grid,axis=1),axis=-1);gy=np.linalg.norm(np.diff(grid,axis=0),axis=-1)
    return out,alpha,coverage,apply_h(screen_h,SCREEN),apply_h(hold_h,OCC),[float(gx.max()),float(gy.max())]


def panel(dest,sources,actual,frames,stats,texture):
    im=Image.new('RGB',(1032,538),(14,22,31));d=ImageDraw.Draw(im);title=ImageFont.load_default(size=22);text=ImageFont.load_default(size=14);sub=ImageFont.load_default(size=16)
    d.text((16,10),'KIMO / Perspective-correct tracked mixed-scale insert',font=title,fill='#edf5fa');d.text((16,39),f'Actual native sealed CC0 plate | Reviewed {TW}x{TH} FLOAT sample-center texture; joint subpixel occlusion.',font=text,fill='#b7ccdc')
    for j,i in enumerate((0,3)):
        y=90+j*211;alpha,screen,occ=frames[i]
        for k,name,img in [(0,f'Original display + foreground / frame {i}',sources[i]),(1,f'Native bilinear replacement / frame {i}',actual[i]),(2,f'Actual visible insert coverage / frame {i}',None)]:
            x=16+k*336;d.text((x,y-22),name,font=sub,fill='#e2eef4');p=display(img) if img is not None else Image.fromarray(np.repeat(np.uint8(np.rint(np.clip(alpha,0,1)*255))[:,:,None],3,axis=2))
            if k==0:
                pd=ImageDraw.Draw(p);pd.line([tuple(v) for v in np.vstack([screen,screen[:1]])],fill='#43d7ed',width=2);pd.line([tuple(v) for v in np.vstack([occ,occ[:1]])],fill='#ffcf67',width=2)
            im.paste(p,(x,y))
    d.text((16,493),f"Independent RGBA error {stats['max_measured_fit_rgba_error']:.3g} | Unchanged exterior >= {min(stats['outside_exact_pixels']):,} px/frame | Max x/y cell {max(stats['x_edge']):.2f}/{max(stats['y_edge']):.2f}px",font=text,fill='#a3e4d6');d.text((16,513),'Authored controlled planar motion and occluder geometry; no inferred source resolution or scene depth.',font=text,fill='#9fb5c4');im.save(dest/'comparison.png')


def run(binary,stock,out):
    path,masks,original_texture,tex,evidence=prepare(stock,out);tex=make_low_tex(tex);texture=out/'reviewed-mixed-insert.kimopx';write_texture(texture,tex)
    evidence['original_highres_texture_sha256']=evidence['texture_sha256'];evidence['texture_sha256']=sha(texture);evidence['texture_resolution']=[TW,TH];evidence['texture_profile']='Separately authored reviewed real-stock FLOAT associated sample-center reconstruction; x magnified and y minified. No automatic input resizing.'
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'examples'));from mcp_client import Kimo,KimoError
    os.environ['KIMO_INLINE_IMAGES']='0';os.environ['KIMO_OBSERVE']='off';refusals={};stats={'outside_exact_pixels':[],'known_motion_corner_errors_px':{},'max_measured_fit_rgba_error':0.,'independent_refinement_error':0.,'x_edge':[],'y_edge':[]}
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip,asset,sealed,fits,known,planes=track(c,path,masks);stats['known_motion_corner_errors_px']={k:v['max_known_shape_error_px'] for k,v in known.items()};sources=render(c,out/'original-native')
        req={'target_clip_id':clip,'expect_source_sha256':sha(path),'planes':planes,'screen_id':'screen','texture_path':str(texture),'expect_texture_sha256':sha(texture),'texture_width':TW,'texture_height':TH,'texture_working_gamut':0,'min_heldout':6,'max_heldout_p95_px':STRICT,'include_rows':True}
        def reject(label,needle,tool,**args):
            before=c('get_project')
            try:c(tool,**args)
            except KimoError as e:assert needle in str(e),(label,str(e));assert before==c('get_project'),label;refusals[label]=str(e)
            else:raise AssertionError(label)
        reject('default_minify_mixed_scale','minification-only','apply_track_fit_plate_insert',**req)
        req['texture_filter']='projected_bilinear_integral'
        reject('unknown_filter','texture_filter','apply_track_fit_plate_insert',**dict(req,texture_filter='unverified'))
        reject('wrong_texture_hash','texture SHA/raster verification','apply_track_fit_plate_insert',**dict(req,expect_texture_sha256='0'*64))
        reject('wrong_gamut','working gamut','apply_track_fit_plate_insert',**dict(req,texture_working_gamut=1))
        before=c('get_project');plan=c('apply_track_fit_plate_insert',**req);assert plan['ready'] and plan['measurement_source']['batch_id']==sealed['batch_id'] and len(plan['area_rows'])==4 and before==c('get_project')
        for row in plan['area_rows']:assert row['max_projected_interpolation_cell_edge_px']>1 and row['max_relative_basis_quadrature_error_bound']<1e-8 and row['quadrature_evaluations']>0
        reject('stale_plan','plan_drift','apply_track_fit_plate_insert',**dict(req,dry_run=False,expect_revision=plan['revision'],expect_plan_sha256='0'*64))
        applied=c('apply_track_fit_plate_insert',**dict(req,dry_run=False,expect_revision=plan['revision'],expect_plan_sha256=plan['plan_sha256']));assert applied['applied'];actual=render(c,out/'bilinear-native')
        c('undo');undo=render(c,out/'undo-native');assert np.array_equal(undo.view(np.uint32),sources.view(np.uint32));c('redo');redo=render(c,out/'redo-native');assert np.array_equal(redo.view(np.uint32),actual.view(np.uint32))
        project=out/'bilinear-insert.kimo';c('save_project',path=str(project));p=json.loads(project.read_text());assert p['kimo']['schema_version']==26;v=copy.deepcopy(p);v['kimo']['schema_version']=25;bad=out/'downgraded.kimo';bad.write_text(json.dumps(v));reject('schema_downgrade','schema_version 26','load_project',path=str(bad))
        # Keep both original-media and texture reviewed SHA identities;
        # unsupported package profiles refuse rather than unpinning.
        reject('legacy_collect_refused','content-pinned originals require verified original path transfer','collect_project',dest_dir=str(out/'bad-legacy-collect'))
        reject('verified_package_refused','external dependency','collect_verified_original_media',dest_dir=str(out/'bad-verified-package'))
        relocated_dir=out/'relocated-project';relocated_dir.mkdir();new_source=relocated_dir/path.name;new_texture=relocated_dir/texture.name
        shutil.copyfile(path,new_source);shutil.copyfile(texture,new_texture);assert sha(new_source)==sha(path) and sha(new_texture)==sha(texture)
        paths={asset:str(new_source)};rp=c('plan_verified_media_relink',paths=paths);assert rp['verified_count']==1
        applied_relink=c('apply_verified_media_relink',paths=paths,plan_id=rp['plan_id']);assert applied_relink['relinked']==1 and c('verify_original_media')['verified']==1
        relocated_project=relocated_dir/'project.kimo';c('save_project',path=str(relocated_project));moved=json.loads(relocated_project.read_text());strings=moved['tracks'][0]['clips'][0]['effects'][0]['strings'];assert Path(strings['aux_path']).resolve()==texture;strings['aux_path']=new_texture.name;relocated_project.write_text(json.dumps(moved,indent=2)+'\n')
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;c('load_project',path=str(relocated_project));assert c('verify_original_media')['verified']==1;deps=c('list_dependencies',check_hash=True);item=next(r for r in deps['items'] if r['field'].endswith('.strings.aux_path'));relocated=Path(item['resolved']);assert relocated==new_texture and sha(relocated)==sha(texture);original_item=next(r for r in deps['items'] if r['field']==f'assets[{asset}].path');assert Path(original_item['resolved'])==new_source and sha(new_source)==sha(path);again=render(c,out/'relocated-native');assert np.array_equal(again.view(np.uint32),actual.view(np.uint32))
        data=relocated.read_bytes();decoy=bytearray(data);decoy[16:20]=struct.pack('<f',.123456);st=relocated.stat();relocated.write_bytes(decoy);os.utime(relocated,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert relocated.stat().st_size==st.st_size and relocated.stat().st_mtime_ns==st.st_mtime_ns
        target=out/'bad-texture-export'
        try:c('export_scene_linear_exr_sequence',dest_dir=str(target),start_frame=0,frame_count=1,alpha_mode='associated')
        except KimoError as e:assert 'texture SHA/raster verification' in str(e),str(e);assert not target.exists();refusals['same_stat_texture_change']=str(e)
        else:raise AssertionError('same-stat texture change published')
        finally:relocated.write_bytes(data);os.utime(relocated,ns=(st.st_atime_ns,st.st_mtime_ns))
        again=render(c,out/'restored-native');assert np.array_equal(again.view(np.uint32),actual.view(np.uint32))
    frames=[]
    for i in range(4):
        h=np.asarray(known['screen']['H'][i]);o=np.asarray(known['occluder']['H'][i]);ref,alpha,cov,screen,occ,edges=independent_frame(sources[i],tex,h,o)
        if i in (0,3):
            refined,*_=independent_frame(sources[i],tex,h,o,refine=True);delta=float(np.max(np.abs(ref.astype(np.float64)-refined.astype(np.float64))));assert delta<2e-7;stats['independent_refinement_error']=max(stats['independent_refinement_error'],delta)
        err=float(np.max(np.abs(actual[i].astype(np.float64)-ref.astype(np.float64))));stats['max_measured_fit_rgba_error']=max(stats['max_measured_fit_rgba_error'],err);assert err<2e-6,(i,err);outside=cov<=1e-12;assert np.array_equal(actual[i][outside].view(np.uint32),sources[i][outside].view(np.uint32));stats['outside_exact_pixels'].append(int(outside.sum()));stats['x_edge'].append(edges[0]);stats['y_edge'].append(edges[1]);assert edges[0]>1 and edges[1]<1.;frames.append((alpha,screen,occ));print('independent native mixed-scale full frame',i,err,flush=True)
    stats['complete_native_rgba_words']=int(actual.size);stats['quadrature_max_relative_basis_bound']=max(r['max_relative_basis_quadrature_error_bound'] for r in plan['area_rows']);stats['quadrature_evaluations']=sum(r['quadrature_evaluations'] for r in plan['area_rows']);stats['relocated_and_restored_native_words_exact']=int(actual.size*2);panel(out,sources,actual,frames,stats,tex)
    proof={**evidence,'binary_sha256':sha(binary),'measurement_source':sealed,'fits':fits,'known':known,'plan':plan,'stats':stats,'refusals':refusals,'oracle':'Independent 8x8 corner homography solve, direct inverse global UV and sample-center associated bilinear interpolation, polygon clipping minus holdout intersection and symmetric positive degree-five triangle integration; independently subdivided convergence check.','files_sha256':{str(p.relative_to(out)):sha(p) for p in out.rglob('*') if p.is_file()}};(out/'proof.json').write_text(json.dumps(proof,indent=2)+'\n');print(json.dumps({'stats':stats,'refusals':list(refusals),'panel_sha256':sha(out/'comparison.png')},indent=2))


if __name__=='__main__':
    a=argparse.ArgumentParser(description=__doc__);a.add_argument('binary',type=Path);a.add_argument('stock',type=Path);a.add_argument('out',type=Path);p=a.parse_args();run(p.binary.resolve(),p.stock.resolve(),p.out.resolve())

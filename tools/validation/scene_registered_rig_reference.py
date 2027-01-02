#!/usr/bin/env python3
"""Independent planar articulated LBS/DQ/morph geometry and true native
camera/shadow/probe lighting. Actual registered EXR package SDK readback,
distinct rig placement, sparse corrective order, and late refusal invariance."""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
import OpenEXR as exr
from scene_registered_sequence_reference import Kimo,KimoError,sha,fname,write_sequence,read,request,plate_pixels,verify_package,FIRST,N,D,mat
from scene_registered_cutout_reference import uv_quad,matrix
from scene_registered_texture_reference import reviewed_tiff
from scene_registered_probe_reference import directions,probe_file,map_values
C='render_scene3d_registered_composite_sequence'
X=[-1.15,-.35,.45,1.35]
Y=[-.33,.33]
P=np.array([[x,y,0.] for x in X for y in Y],dtype='f4').astype(float)
UV=np.array([[i/(len(X)-1),j] for i in range(len(X)) for j in range(2)],dtype='f4').astype(float)
TRI=np.array([[2*i,2*i+1,2*i+2] if j==0 else [2*i+1,2*i+3,2*i+2] for i in range(3) for j in range(2)])
WEIGHTS=np.repeat([0.,.28,.72,1.],2)
DELTA=np.array([[0.,0.,0.],[0.,.13,0.],[.05,0.,0.],[0.,.11,0.],[0.,-.1,0.],[.07,.2,0.],[.12,-.02,0.],[.22,.16,0.]])
TIMES=[100*D/N,104*D/N]
ANG=[-35.,118.]
ROOT=np.array([[-.2,.08,0.],[.12,-.11,0.]])
PIVOT=np.array([.18,.03,0.])
PLACEMENTS=[(-.68,-.34,2.25),(.42,.12,2.78),(1.45,.57,3.22)]
DRAW_SOURCES=[0,1,0]
COLORS=np.array([[.52,.34,.13],[.21,.50,.73]])
METAL=[.33,.15];ROUGH=[.56,.65]
GEL=(-1.7,-.71,-.63,.48);GZ=1.5;TAU=np.array([.41,.08,.79])
AMBIENT=np.array([.37,.28,.44]);DIR=np.array([-.27,.16,-1.]);DIR=DIR/np.linalg.norm(DIR)
POINT=np.array([-.35,-.42,.66]);INT=np.array([2.5,3.7,2.1])
MASK=np.array([[0,1,1],[1,0,1],[1,1,0]],dtype=bool)

def trx(p):return dict(translation=list(p),rotation=[1,0,0,0],scale=[1,1,1])
def rz(angle):a=math.radians(angle)/2;return [math.cos(a),0.,0.,math.sin(a)]
def vertex(p,uv):return dict(position=list(p),uv=list(uv),normal=[0,0,-1],tangent=[1,0,0,-1])
def stream(p):return dict(kind='stream',stream=dict(vertices=[vertex(x,uv) for x,uv in zip(p,UV)],indices=TRI.tolist()))
def rig(method):
    weights=[[dict(joint=j,weight=float(w)) for j,w in [('root',1-v),('tip',v)] if w] for v in WEIGHTS]
    # Arbitrary joint order and rewound key signs challenge native ID
    # hierarchy and quaternion shortest-arc logic without changing motion.
    joints=[dict(id='tip',parent='root',bind_local=trx(PIVOT),pose_local=None,
                 keys=[dict(time=t,local=dict(trx(PIVOT),rotation=[q if i==0 else -q for q in rz(angle)])) for i,(t,angle) in enumerate(zip(TIMES,ANG))]),
            dict(id='root',parent=None,bind_local=trx([0]*3),pose_local=None,
                 keys=[dict(time=t,local=trx(p)) for t,p in zip(TIMES,ROOT)])]
    morph=dict(id='edge_bloom',weight=0.,keys=[dict(time=TIMES[0],weight=.08),dict(time=TIMES[1],weight=.83)],
               deltas=[dict(vertex=i,position=d.tolist(),normal=[0]*3,tangent=[0]*3) for i,d in enumerate(DELTA) if np.any(d)])
    return dict(kind='skin',skin=dict(stream=stream(P)['stream'],joints=joints,weights=weights,method=method,morphs=[morph]))

def rotate(p,angle):
    c=np.cos(angle);s=np.sin(angle);x=p[:,0];y=p[:,1]
    return np.stack([c*x-s*y,s*x+c*y,p[:,2]],-1)

def posed(f,method,mode=''):
    f=np.clip(f,0.,1.);theta=np.deg2rad(ANG[0]+(ANG[1]-ANG[0])*f)
    w=WEIGHTS
    points=P.copy()
    if mode!='no-morph':points=(points+(.08+.75*f)*DELTA).astype('f4').astype(float)
    if method=='linear_blend' or mode=='force-lbs':
        relative=points-PIVOT
        result=points*(1-w[:,None])+(PIVOT+rotate(relative,np.full(len(P),theta)))*w[:,None]
    else:
        # Both joint rigid motions share a pivot and common translation.
        # Normalized dual-quaternion blend reduces analytically to a
        # rotation about this pivot by 2 atan2 of weighted half-angle sums.
        angle=2*np.arctan2(w*np.sin(theta/2),(1-w)+w*np.cos(theta/2))
        result=PIVOT+rotate(points-PIVOT,angle)
    p=result+ROOT[0]*(1-f)+ROOT[1]*f
    return p.astype('f4').astype(float)

def authored(source,dg,dest,maps,probe):
    a=request(source,dg,dest);s=a['scene']
    s['sources']=[rig('linear_blend'),rig('dual_quaternion'),uv_quad(GEL)]
    s['nodes']=[dict(source=i,material=i,world=matrix(*pl)) for i,pl in zip(DRAW_SOURCES,PLACEMENTS)]
    s['nodes'].append(dict(source=2,material=2,world=matrix(0,0,GZ)))
    s['materials']=[dict(mat(),double_sided=True,albedo=c.tolist(),metallic=m,roughness=r) for c,m,r in zip(COLORS,METAL,ROUGH)]
    s['materials'].append(dict(mat(),albedo=[0]*3,roughness=1.,double_sided=True))
    s['lights']=[dict(kind='directional',travel_direction=[.27,-.16,1.],radiance=[3.,1.8,2.4]),
                 dict(kind='point',position=POINT.tolist(),intensity=INT.tolist(),min_distance=.1)]
    a['animation']['nodes']=[]
    a['animation']['lights']=[dict(light=0,radiance=dict(times=TIMES,values=[[3.,1.8,2.4],[1.9,3.4,1.5]]))]
    a['options']['ambient_irradiance']=AMBIENT.tolist();a['options']['receiver']['half_size']=[4.,3.]
    a['reviewed_textures']=maps
    a['cutout_materials']=[dict(material=1,slot=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=False),cutoff=.5)]
    a['thin_absorbers']=[dict(material=2,normal_optical_depth=TAU.tolist())]
    a['reviewed_environment']=probe
    return a

def draw_triangles(f,mode):
    poses=[posed(f,'linear_blend',mode),posed(f,'dual_quaternion',mode)]
    return [(i,np.array(poses[DRAW_SOURCES[i]]+pl,dtype='f4').astype(float)) for i,pl in enumerate(PLACEMENTS)]

def cast(o,d,geometry,min_t,max_t,skip_draw=None):
    best=np.broadcast_to(max_t,d.shape[:-1]).copy();winner=np.full(best.shape,-1,int)
    for idx,points in geometry:
        z=points[0,2];t=(z-o[...,2])/d[...,2];p=(o+t[...,None]*d)[...,:2]
        permitted=(t>=min_t)&(t<best)
        if skip_draw is not None:permitted&=(skip_draw!=idx)
        for a,b,c in TRI:
            pa,pb,pc=points[[a,b,c],:2]
            M=np.stack([pb-pa,pc-pa],axis=1)
            w=(p-pa)@np.linalg.inv(M).T
            inside=(w[...,0]>=0)&(w[...,1]>=0)&(w.sum(-1)<=1.)
            if DRAW_SOURCES[idx]==1:
                uv=UV[a]+w[...,0,None]*(UV[b]-UV[a])+w[...,1,None]*(UV[c]-UV[a])
                ij=np.clip(np.floor(uv*3).astype(int),0,2)
                inside&=MASK[ij[...,1],ij[...,0]]
            visible=inside&permitted
            best=np.where(visible,t,best);winner=np.where(visible,idx,winner)
    return best,winner

def normalized(d):return d/np.linalg.norm(d,axis=-1,keepdims=True)
def gel(o,d,end):
    t=(GZ-o[...,2])/d[...,2];p=o+t[...,None]*d
    x0,x1,y0,y1=GEL;inside=(t>0.)&(t<end)&(p[...,0]>=x0)&(p[...,0]<=x1)&(p[...,1]>=y0)&(p[...,1]<=y1)
    return np.exp(-np.where(inside[...,None],TAU/abs(normalized(d)[...,2,None]),0.))

def oracle(frame,plate,beams,mode='',calibrated_rays=None):
    h,w=plate.shape[:2];origin=np.array([-.177+.49*(frame-100)/4,0.,0.])
    y,x,sy,sx=np.indices((h,w,2,2))
    d=np.stack([(x+(sx+.5)/2-w/2)/h,(y+(sy+.5)/2-h/2)/h,np.ones_like(x)],-1)
    if calibrated_rays is not None:d=calibrated_rays
    o=np.broadcast_to(origin,d.shape);view=normalized(-d);nv=-view[...,2,None]
    out=np.zeros((h,w,3));untouched=np.ones((h,w,3),bool)
    stats=dict(foreground=0,foreground_blocks=0,receiver_blocks=0,dq_foreground=0,lbs_foreground=0,fg_probe=0,rec_probe=0)
    for tap in [-.375,-.125,.125,.375]:
        f=(frame+tap-100)/4;geo=draw_triangles((frame-100)/4 if mode=='center-poses' else f,mode)
        depth,draw=cast(o,d,geo,.1,4.);fg=draw>=0;material=np.where(draw==1,1,0);p=o+depth[...,None]*d
        stats['foreground']+=int(fg.sum());stats['dq_foreground']+=int((draw==1).sum());stats['lbs_foreground']+=int(((draw==0)|(draw==2)).sum())
        ct=gel(o,d,depth)
        color=COLORS[material];metal=np.array(METAL)[material][...,None];rough=np.array(ROUGH)[material][...,None]
        rgb=AMBIENT*color*(1-metal)/math.pi
        full=np.broadcast_to(AMBIENT,d.shape).copy();vis=full.copy()
        rad=np.array([3.,1.8,2.4])+f*np.array([-1.1,1.6,-.9]);point=POINT-p;dist=np.linalg.norm(point,axis=-1)
        controls=[(np.broadcast_to(DIR,d.shape),np.broadcast_to(rad,d.shape),np.full(depth.shape,4e9)),
                  (point/dist[...,None],INT/dist[...,None]**2,dist)]
        controls +=[(np.broadcast_to(l,d.shape),np.broadcast_to(e,d.shape),np.full(depth.shape,4e9)) for l,e in beams if l[2]<0]
        for i,(l,e,lim) in enumerate(controls):
            end,block=cast(p,l,geo,1e-9,lim,draw)
            hit=block>=0;t=gel(p,l,end);t=np.where(hit[...,None],0.,t)
            stats['foreground_blocks']+=int((fg&hit).sum());stats['receiver_blocks']+=int((~fg&hit).sum())
            if i>=2:stats['fg_probe']+=int(fg.sum());stats['rec_probe']+=int((~fg).sum())
            nl=np.maximum(-l[...,2,None],0.);half=normalized(l+view);nh=-half[...,2,None];vh=(view*half).sum(-1,keepdims=True);a2=rough**4
            fr=.04*(1-metal)+color*metal;fr=fr+(1-fr)*(1-vh)**5
            nd=a2/(math.pi*(1+nh**2*(a2-1))**2)
            gv=.5/(nl*np.sqrt(nv*nv*(1-a2)+a2)+nv*np.sqrt(nl*nl*(1-a2)+a2))
            br=(1-metal)*(1-fr)*color/math.pi + fr*nd*gv
            rgb+=br*nl*e*t;full+=e*nl;vis+=e*nl*t
        ratio=vis/full
        untouched&=np.all((~fg[...,None])&(ratio==1.)&(ct==1.),axis=(2,3))
        out+=(np.where(fg[...,None],rgb,plate[:,:,None,None,:3]*ratio)*ct).sum(axis=(2,3))
    result=plate.copy();result[...,:3]=np.where(untouched,plate[...,:3],out/16)
    return result,stats

def run(exe,out):
    out.mkdir(exist_ok=False,parents=True)
    maps=[reviewed_tiff(out/'cutout.tiff',np.repeat((MASK.astype('u2')*65535)[...,None],3,-1),dict(kind='data'))]
    values=map_values();probe=probe_file(out/'key-dome.exr',values,8,-18.);beams=directions(values,8,-18.)
    plates=[plate_pixels(FIRST+i,24,16) for i in range(3)]
    source=out/'reviewed-plates';m,dg=write_sequence(source,plates);a=authored(source,dg,out/'native-articulation',maps,probe)
    report=dict(binary_sha256=sha(exe),sdk=exr.__version__,frames=[],refusals={})
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);images,replay=verify_package(k,r,out/'native-articulation',plates,m)
        assert replay['timeline_exact_numeric_words']==replay['timeline_exact_bit_words']==4608
        summary=r['articulated_stats'];actual=summary['actual']
        # Two actual posed sources for three nodes at 12 exact taps.
        assert actual==dict(posed_stream_builds=24,unique_posed_vertices=192,unique_posed_triangles=144,instanced_posed_triangles=216)
        assert r['compiled_triangle_samples']==240
        assert json.loads((out/'native-articulation'/'provenance.json').read_text())['articulated_stats']==summary
        report.update(timeline=replay,articulation=summary)
        # Native bake is not the oracle. Compare it to independently authored
        # weighted pivot math and explicit sparse-before-skin positions.
        pose_max=0.;dq_dif=[]
        for f in [0.,.125,.37,.71,1.]:
            b=k.call('bake_scene3d_skins',scene=a['scene'],time=TIMES[0]+(TIMES[1]-TIMES[0])*f)
            pp=[]
            for i,method in enumerate(['linear_blend','dual_quaternion']):
                v=np.array([v['position'] for v in b['scene']['sources'][i]['stream']['vertices']],dtype='f4')
                expected=posed(f,method).astype('f4')
                np.testing.assert_allclose(v,expected,rtol=0.,atol=2e-7);pose_max=max(pose_max,float(np.max(abs(v-expected))));pp.append(v)
            dq_dif.append(float(np.max(abs(pp[0]-pp[1]))))
        report['independent_pose_max_abs']=pose_max;report['max_actual_lbs_dq_position_difference']=max(dq_dif)
        assert max(dq_dif)>.1
        for i,image in enumerate(images):
            f=FIRST+i;want,metrics=oracle(f,plates[i],beams);st=r['frame_stats'][i]['stats']
            np.testing.assert_allclose(image,want,rtol=0.,atol=1.5e-6)
            assert st['foreground_subsamples']==metrics['foreground'],(st,metrics)
            assert st['foreground_blocked_rays']==metrics['foreground_blocks'] and st['receiver_blocked_rays']==metrics['receiver_blocks'],(st,metrics)
            assert st['reviewed_probe']['foreground_shadow_rays']==metrics['fg_probe'] and st['reviewed_probe']['receiver_shadow_rays']==metrics['rec_probe']
            assert st['articulated_rigs']['posed_stream_builds']==8 and metrics['dq_foreground']>0 and metrics['lbs_foreground']>0
            controls={q:float(np.max(abs(image.astype(float)-oracle(f,plates[i],beams,q)[0]))) for q in ['no-morph','force-lbs','center-poses']}
            report['frames'].append(dict(frame=f,max_abs=float(np.max(abs(want.astype(float)-image))),exact_words=int((want.view('u4')==image.view('u4')).sum()),
                independent_counts=metrics,wrong_controls=controls,native_stats=st))
        assert all(max(x['wrong_controls'][q] for x in report['frames'])>.01 for q in controls)
        assert sum(f['independent_counts']['foreground_blocks'] for f in report['frames'])>0
        assert sum(f['independent_counts']['receiver_blocks'] for f in report['frames'])>0
        # Exact rest geometry identity, including unchanged source signed
        # zero words, with W30 probe, cutout and optical profiles unchanged.
        rest=copy.deepcopy(a);rest['output_dir']=str(out/'rig-rest')
        for s in rest['scene']['sources'][:2]:
            for j in s['skin']['joints']:j['keys']=[]
            for m0 in s['skin']['morphs']:m0['keys']=[]
        k.call(C,**rest);legacy=copy.deepcopy(rest);legacy['scene']['sources'][:2]=[stream(P),stream(P)];legacy['output_dir']=str(out/'legacy-rest')
        lr=k.call(C,**legacy);assert 'articulated_stats' not in lr
        for f in range(FIRST,FIRST+3):np.testing.assert_array_equal(read(out/'rig-rest'/fname(f)).view('u4'),read(out/'legacy-rest'/fname(f)).view('u4'))
        report['legacy_rest_exact_words']=4608

        # A genuinely 3D twist around X, not a planar motion shortcut:
        # equal weights blend identity with a 160° child rotation. DQ
        # retains radius and rotates by 80°, while LBS scales by cos80.
        twist=copy.deepcopy(a)
        for key in ['reviewed_textures','cutout_materials','thin_absorbers','reviewed_environment']:twist.pop(key)
        twist['animation']={};twist['scene']['materials']=twist['scene']['materials'][:1]
        twist['scene']['nodes']=[dict(source=0,material=0,world=matrix(0,0,2.35))]
        twist['scene']['lights']=[dict(kind='directional',travel_direction=[.17,-.93,1.],radiance=[1.5,2.4,3.1])]
        twsrc=uv_quad((-1.35,1.35,-1.1,1.1))['stream']
        t0=FIRST*D/N
        sc=dict(stream=twsrc,joints=[dict(id='root',parent=None,bind_local=trx([0]*3),pose_local=None,keys=[]),
            dict(id='twist',parent='root',bind_local=trx([0]*3),pose_local=None,keys=[dict(time=t0,local=dict(trx([0]*3),rotation=[math.cos(math.radians(80)),math.sin(math.radians(80)),0,0]))])],
            weights=[[dict(joint='root',weight=.5),dict(joint='twist',weight=.5)] for _ in twsrc['vertices']],morphs=[],method='linear_blend')
        twist['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
        rad=math.radians(80);c=math.cos(rad);ss=math.sin(rad)
        measured={}
        for method in ['linear_blend','dual_quaternion']:
            sc['method']=method;twist['scene']['sources']=[dict(kind='skin',skin=sc)];twist['output_dir']=str(out/(method+'-3d'))
            rr=k.call(C,**twist);expected=copy.deepcopy(twist);stream3=copy.deepcopy(twsrc)
            shrink=c if method=='linear_blend' else 1.
            for v in stream3['vertices']:
                x,y,z=np.array(v['position'],dtype='f4').astype(float)
                v['position']=np.array([x,shrink*(c*y-ss*z),shrink*(ss*y+c*z)],dtype='f4').astype(float).tolist()
                v['normal']=np.array([0,ss,-c],dtype='f4').astype(float).tolist()
            expected['scene']['sources']=[dict(kind='stream',stream=stream3)];expected['output_dir']=str(out/(method+'-independent-3d'))
            k.call(C,**expected);err=0.
            for f in range(FIRST,FIRST+3):
                x=read(out/(method+'-3d')/fname(f));y=read(out/(method+'-independent-3d')/fname(f))
                np.testing.assert_allclose(x,y,atol=5e-7,rtol=0);err=max(err,float(np.max(abs(x.astype(float)-y))))
            measured[method]=dict(max_abs=err,actual_camera_coverage=rr['frame_stats'][0]['stats']['foreground_subsamples'],actual_receiver_shadow_blocks=rr['frame_stats'][0]['stats']['receiver_blocked_rays'],
                independently_expected_yz_radius_scale=shrink)
        assert measured['dual_quaternion']['actual_camera_coverage']>measured['linear_blend']['actual_camera_coverage']
        assert measured['dual_quaternion']['actual_receiver_shadow_blocks']!=measured['linear_blend']['actual_receiver_shadow_blocks']
        report['true_3d_twist']=measured

        def fail(name,q,needle):
            target=out/f'refused-{name}';q=dict(q,output_dir=str(target))
            try:k.call(C,**q)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not target.exists() and not list(out.glob('.kimo-verified-sequence-*'))
                report['refusals'][name]=str(e)
            else:raise AssertionError('accepted '+name)
        b=copy.deepcopy(a);b['scene']['sources'][0]['skin']['weights'][2].append(dict(joint='root',weight=.1));fail('duplicate-weight',b,'distinct')
        b=copy.deepcopy(a);b['scene']['sources'][1]['skin']['joints'][0]['keys'][1]['local']['scale']=[2,1,1];fail('nonrigid-DQ',b,'rigid relative')
        b=copy.deepcopy(a);b['thin_absorbers'].append(dict(material=0,normal_optical_depth=[1,2,3]));fail('deforming-optical-sheet',b,'cannot bind thin optical sheets')
        b=copy.deepcopy(a);b['scene']['sources'].append(rig('linear_blend'));fail('unbound-rig',b,'must bind')
        b=copy.deepcopy(a)
        for i in range(15):
            b['scene']['sources'].append(rig('linear_blend'));b['scene']['nodes'].append(dict(source=len(b['scene']['sources'])-1,material=0,world=matrix(9+i,0,2.)))
        b['reviewed_environment']['sha256']='0'*64;fail('rig-count-before-probe-open',b,'sixteen unique')
        # Force a truly later degenerate native morph before any EXR package
        # is published, after the first two valid frames have staged.
        b=request(source,dg,out/'late');b['animation']={};s=rig('linear_blend')['skin']
        s['joints']=[dict(id='root',parent=None,bind_local=trx([0]*3),pose_local=None,keys=[])]
        s['weights']=[[dict(joint='root',weight=1.)] for _ in P]
        s['morphs']=[dict(id='late_fold',weight=0.,keys=[dict(time=102.40*D/N,weight=0.),dict(time=102.45*D/N,weight=1.)],
                       deltas=[dict(vertex=1,position=(P[0]-P[1]).tolist(),normal=[0]*3,tangent=[0]*3)])]
        b['scene']['sources']=[dict(kind='skin',skin=s)];fail('late-degenerate-deformation',b,'morphed mesh')
        assert sha(Path(probe['source_path']))==probe['sha256']
    (out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""Original authored animated manta sculptures over CC0 aerial footage.
Native DQ joint hierarchy, sparse edge camber morph, shared instances,
actual poses at the box shutter, direct-light + reviewed HDR dome shadows.
"""
import argparse,copy,json,math
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from scene_registered_rig_reference import trx
from scene_registered_texture_reference import reviewed_tiff
from scene_registered_sequence_reference import Kimo,sha,write_sequence,verify_package,read,fname
from scene_registered_sequence_stock import stock_frames,quat_euler
from scene_registered_probe_reference import probe_file
from scene_hdr_studio_study import m,primitive,world,node
from scene_registered_composite_stock import display
C='render_scene3d_registered_composite_sequence'
W,H=240,135

def paint(out):
    n=256;y,x=np.mgrid[:n,:n];u=(x+.5)/n;v=(y+.5)/n
    # A layered enamel pattern with bright brass ribs and tapered teal
    # membrane. Original procedural artwork, not an external texture asset.
    dark=np.array([.019,.13,.16]);light=np.array([.11,.54,.66]);gold=np.array([.72,.33,.065])
    q=(.5+.5*np.cos(20*np.pi*u+5*v+2*np.sin(4*np.pi*v)))[...,None]
    rgb=dark*(1-q)+light*q
    edge=np.minimum(v,1-v)
    veins=np.minimum(abs(np.sin(9*np.pi*u+.6*np.cos(8*np.pi*v))),np.minimum(edge*24,np.abs(v-(.5+.08*np.sin(8*np.pi*u)))*30))
    seam=np.clip((.12-veins)*18,0,1)[...,None]
    rgb=rgb*(1-seam)+gold*seam
    rgb16=np.rint(rgb*65535).astype('u2')
    return reviewed_tiff(out/'manta-enamel.tiff',rgb16,dict(kind='color',gamut_id=0,transfer='linear'))

def rig():
    vs=[];fs=[];weights=[];deltas=[];nu=10;nv=8
    for sign,label in [(-1,'left'),(1,'right')]:
        base=len(vs)
        def point(u,v):
            x=.16+1.69*u
            lead=-.40-.15*np.sin(np.pi*u)+.23*u**2
            trail=.55+.35*np.sin(np.pi*u)-.57*u**2
            # Taper chord at the outer ray but keep a nondegenerate tip.
            y=lead+(trail-lead)*v
            z=.075*np.sin(np.pi*u)*np.sin(np.pi*v)+.11*u*u
            return np.array([sign*x,y,z])
        for i in range(nu+1):
            u=i/nu
            for j in range(nv+1):
                v=j/nv;p=point(u,v)
                du=point(u+1e-5,v)-point(u-1e-5,v);dv=point(u,v+1e-5)-point(u,v-1e-5)
                n=np.cross(du,dv);n/=np.linalg.norm(n)
                if n[2]>0:n=-n
                t=du/np.linalg.norm(du);hand=1 if np.dot(np.cross(n,t),dv)>0 else -1
                vs.append(dict(position=p.tolist(),normal=n.tolist(),uv=[u,v],tangent=[*t.tolist(),hand]))
                tip=np.clip((u-.42)/.52,0.,1.)
                root=(1-u)**5
                shoulder=(1-root)*(1-tip);tip=(1-root)*tip
                row=[(label+'_tip',tip),(label+'_shoulder',shoulder),('root',root)]
                weights.append([dict(joint=k,weight=float(w)) for k,w in row if w>1e-12])
                if i>=4:
                    delta=[sign*.08*u*u,.035*np.sin(np.pi*v)*u,.12*u*u*np.sin(np.pi*v)]
                    deltas.append(dict(vertex=len(vs)-1,position=delta,normal=[0,0,0],tangent=[0,0,0]))
        for i in range(nu):
            for j in range(nv):
                a=base+i*(nv+1)+j;b=a+1;c=a+nv+1;d=c+1
                cs=[[a,b,c],[b,d,c]]
                if sign<0:cs=[list(reversed(x)) for x in cs]
                fs.extend(cs)
    times=[-.075,.16]
    joints=[dict(id='root',parent=None,bind_local=trx([0]*3),pose_local=None,keys=[])]
    for sign,label in [(-1,'left'),(1,'right')]:
        po=[sign*.20,0.,0.];tip=[sign*.76,0.,0.]
        joints.append(dict(id=label+'_shoulder',parent='root',bind_local=trx(po),pose_local=None,
            keys=[dict(time=t,local=dict(trx(po),rotation=quat_euler(0,sign*a,sign*b))) for t,a,b in zip(times,[45.,-32.],[-8.,15.])]))
        joints.append(dict(id=label+'_tip',parent=label+'_shoulder',bind_local=trx(tip),pose_local=None,
            keys=[dict(time=t,local=dict(trx(tip),rotation=quat_euler(sign*5.,sign*a,sign*b))) for t,a,b in zip(times,[24.,-16.],[4.,-10.])]))
    morph=dict(id='tip_camber',weight=0.,keys=[dict(time=times[0],weight=.1),dict(time=times[1],weight=.85)],deltas=deltas)
    return dict(kind='skin',skin=dict(stream=dict(vertices=vs,indices=fs),joints=joints,weights=weights,method='dual_quaternion',morphs=[morph]))

def authored(source,digest,dest,tex,probe):
    wing=rig();body=primitive('sphere',radius=1.,longitude_slices=24,latitude_slices=14)
    nub=primitive('sphere',radius=1.,longitude_slices=18,latitude_slices=10)
    wingmat=m([.72,.92,1.],.52,.41);wingmat.update(double_sided=True,base=dict(image=0,wrap_s='clamp',wrap_t='clamp',linear=True))
    gold=m([.81,.52,.16],.67,.31);dark=m([.065,.23,.29],.38,.45)
    # Both wing draws share exactly one editable posed source each tap.
    scenes=[wing,body,nub];nodes=[]
    def sculpture(x,y,z,scale):
        nodes.extend([node(0,0,world(x,y,z,0,0,-5,[scale]*3)),
                      node(1,1,world(x,y+.05*scale,z-.035*scale,0,0,-5,[.22*scale,.49*scale,.22*scale])),
                      node(2,2,world(x,y-.22*scale,z-.19*scale,0,0,0,[.13*scale,.17*scale,.14*scale]))])
    sculpture(.10,.31,4.2,1.);sculpture(1.56,-.29,5.25,.44)
    lights=[dict(kind='directional',travel_direction=[.52,.35,1.],radiance=[2.4,2.1,1.7])]
    scene=dict(sources=scenes,nodes=nodes,materials=[wingmat,gold,dark],lights=lights,
         camera=dict(eye=[0.,0.,0.],pan=0.,tilt=0.,roll=0.,sensor_height=.73,focal_length=1.,near=.1))
    opts=dict(receiver=dict(center=[0.,.83,7.],normal=[0.,0.,-1.],u_axis=[1.,0.,0.],half_size=[4.6,2.]),ambient_irradiance=[.22,.26,.3],pixel_grid=2)
    return dict(scene=scene,animation={},options=opts,registration='per_frame_frozen_pinhole',
                shutter=dict(open_offset=-1,close_offset=1,denominator=2,samples=2),plate_directory=str(source),manifest_sha256=digest,
                reviewed_textures=[tex],reviewed_environment=probe,output_dir=str(dest))

def panel(out,rest,poses,center,report):
    canvas=Image.new('RGB',(1440,1040),'#111924');d=ImageDraw.Draw(canvas)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=22,c='#e9f3f7'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    def pic(p,x,y,w,h):canvas.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    t(48,26,'KIMO   /   ARTICULATED VFX STUDY',23,'#76ded2')
    t(48,65,'The kinetic manta',42)
    t(48,128,'Native deforming surfaces, sparse curvature corrections and actual registered photo shadows.',24,'#afbfcd')
    d.line((48,172,1392,172),fill='#334658')
    pic(rest[0],48,190,656,369);pic(poses[0],736,190,656,369)
    t(48,575,'Neutral bind geometry',24);t(736,575,'Joint-selected wing and tip deformation',24)
    d.line((48,624,1392,624),fill='#334658')
    for i,x in enumerate([48,382,716]):
        pic(poses[i][24:107,31:204],x,647,311,192)
        t(x,850,f'Actual exposed frame {i+1}',20)
    d.rounded_rectangle((1058,647,1392,895),radius=12,fill='#193140')
    t(1078,661,f"{report['timeline']['timeline_exact_bit_words']:,}",38,'#76ded2')
    t(1078,709,'Exact FLOAT32 replay words',18)
    t(1078,758,f"{report['articulation']['actual']['posed_stream_builds']} poses",30)
    t(1078,797,'One shared rig, two instances',19)
    t(1078,842,'No optical flow / post-warp',18,'#afbfcd')
    t(48,924,'bellergy / CC0 aerial plate. Original enamel and rig geometry; authored receiver, not photographed depth.',20,'#b5c4d2')
    d.line((48,968,1392,968),fill='#334658')
    t(48,986,'Native FLOAT32 EXRs; display linear-to-sRGB only. Each exposure traces the actual skinned geometry.',18)
    canvas.save(out/'native-articulated-manta-panel.png')

def run(exe,stock,out):
    out.mkdir(exist_ok=False,parents=True);tex=paint(out)
    q=np.zeros((8,16,3),'f4');q[4:6,8:10]=[9.,5.5,3.5];q[4:6,4:6]=[2.7,6.,13.]
    probe=probe_file(out/'studio-dome.exr',q,4,8.5)
    plates=stock_frames(stock,W,H);src=out/'reviewed-stock';m,dg=write_sequence(src,plates,first=0,rate=(25,1))
    a=authored(src,dg,out/'animated',tex,probe);rest=copy.deepcopy(a);rest['output_dir']=str(out/'rest')
    skin=rest['scene']['sources'][0]['skin']
    for j in skin['joints']:j['keys']=[]
    for k0 in skin['morphs']:k0['keys']=[]
    center=copy.deepcopy(a);center['output_dir']=str(out/'center');center['shutter']=dict(open_offset=0,close_offset=0,denominator=1,samples=1)
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);poses,replay=verify_package(k,r,out/'animated',plates,m,first=0,rate=(25,1))
        rs=k.call(C,**rest);k.call(C,**center)
    bind=[read(out/'rest'/fname(i),i,(25,1)) for i in range(3)]
    mid=[read(out/'center'/fname(i),i,(25,1)) for i in range(3)]
    stats=r['articulated_stats'];actual=stats['actual'];n=len(skin['stream']['vertices']);tris=len(skin['stream']['indices'])
    assert actual==dict(posed_stream_builds=6,unique_posed_vertices=6*n,unique_posed_triangles=6*tris,instanced_posed_triangles=12*tris)
    assert replay['timeline_exact_bit_words']==W*H*4*3
    metrics=[]
    for i,p in enumerate(poses):
        st=r['frame_stats'][i]['stats'];base=rs['frame_stats'][i]['stats']
        delta=np.max(abs(p.astype(float)-bind[i]),-1);motion=np.max(abs(p.astype(float)-mid[i]),-1)
        assert (delta>.005).sum()>250 and (motion>.005).sum()>15
        assert st['foreground_subsamples']!=base['foreground_subsamples'] and st['receiver_blocked_rays']!=base['receiver_blocked_rays']
        unchanged=np.all(p.view('u4')==plates[i].view('u4'),-1)
        assert int(unchanged.sum())==st['unchanged_pixels']
        metrics.append(dict(frame=i,changed_vs_bind=int((delta>1e-5).sum()),changed_vs_center=int((motion>1e-5).sum()),
            unchanged_original_pixels=int(unchanged.sum()),native_stats=st,bind_foreground_samples=base['foreground_subsamples'],bind_receiver_blocks=base['receiver_blocked_rays']))
        display(p).save(out/f'manta-native-{i}.png')
    report=dict(binary_sha256=sha(exe),source='bellergy / CC0 1.0',source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        stock_derivative_sha256=sha(stock),source_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        size=[W,H],timeline=replay,articulation=stats,unique_rig_vertices=n,unique_rig_triangles=tris,frames=metrics,
        ray_plan=r['planned_rays'],traversal_work=r['actual_traversal_work'])
    panel(out,bind,poses,mid,report);(out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

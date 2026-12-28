#!/usr/bin/env python3
"""Scene-linear authored spherical probe illuminating actual registered native
CG objects, geometric gel and projected receiver in three licensed CC0 shots.
Artist-authored lighting, not recovered photographic HDRI or depth."""
import argparse,copy,json
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from scene_registered_probe_reference import probe_file,solid_angle_source,C
from scene_registered_absorber_stock import authored_gel,authored
from scene_registered_sequence_reference import Kimo,sha,write_sequence,verify_package,read,fname
from scene_registered_sequence_stock import stock_frames
from scene_registered_composite_stock import display
W,H=192,108

def dome_at(out):
    # Three physically independent emitters encoded as finite angular RGB
    # radiance cells, not HDRI background, ambient fill or painted shadow.
    q=np.zeros((16,32,3),'f4')
    q[8:12,18:22]=[22.,11.,5.8];q[6:8,10:12]=[7.,18.,35.];q[12:14,14:18]=[3.,7.,18.]
    # A dim rear-facing region can light visible side-facing normals but
    # must never illuminate a flat -Z receiver through its back.
    q[6:8,28:32]=[1.,2.,3.]
    hdr=probe_file(out/'authored-spherical-studio.exr',q,8,7.)
    display(q/(1+q)).resize((512,256),Image.Resampling.NEAREST).save(out/'probe-display-map.png')
    return hdr,q

def render_panel(out,a,b,c,probe,report):
    C=Image.new('RGB',(1440,1024),'#121822');d=ImageDraw.Draw(C)
    font=Path('/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf')
    def t(x,y,s,n=22,c='#eaf2f8'):
        d.text((x,y),s,font=ImageFont.truetype(str(font),n) if font.is_file() else ImageFont.load_default(size=n),fill=c)
    def pic(v,x,y,w,h):C.paste(display(v).resize((w,h),Image.Resampling.LANCZOS),(x,y))
    t(48,25,'KIMO   /   REGISTERED LIGHTING LAB',23,'#7ce2d6')
    t(48,65,'One light field. Every ray.',42)
    t(48,128,'Native GGX, physical optical filtering and photographic receiver transfer share the HDR light probe.',23,'#b5c4d2')
    d.line((48,168,1392,168),fill='#3d4c60')
    pic(a[1],48,187,656,369);pic(b[1],736,187,656,369)
    t(48,569,'Ambient only — no traced probe',23);t(736,569,'Authored full-sphere HDR light',23)
    pic(c[1],48,633,445,250);t(48,897,'Same radiance map, rotated 180°',20)
    for i,(x,y) in enumerate([(518,633),(518,771)]):
        pic(b[i],[518,518][i],y,220,124)
    p=Image.open(out/'probe-display-map.png').resize((220,110));C.paste(p,(779,633));t(779,754,'Authored RGB spherical source',17)
    d.rounded_rectangle((1030,631,1392,895),radius=12,fill='#1a3040')
    t(1054,650,f"{report['timeline']['timeline_exact_bit_words']:,}",39,'#7ce2d6')
    t(1054,696,'exact FLOAT32 words on replay',18)
    t(1054,743,f"{report['rays']['receiver_shadow_rays']:,}",31)
    t(1054,786,'receiver probe connections',18)
    t(1054,842,'Real radiometry, not a sky overlay',16,'#b5c4d2')
    d.line((48,940,1392,940),fill='#3d4c60')
    t(48,954,'bellergy / CC0 aerial stock • Authored probe & receiver • No captured depth or measured original light reconstruction.',19,'#a5b7c8')
    t(48,989,'Display sRGB only. The native master is scene-linear FLOAT32.',18)
    C.save(out/'native-reviewed-probe-stock-panel.png')

def run(exe,stock,out):
    out.mkdir(parents=True,exist_ok=False);hdr,q=dome_at(out);tex=authored_gel(out)
    plates=stock_frames(stock,W,H);m,dg=write_sequence(out/'reviewed-stock',plates,first=0,rate=(25,1))
    a=authored(out/'reviewed-stock',dg,out/'native-dome',tex)
    a['options']['pixel_grid']=1;a['shutter']['samples']=2
    a['scene']['lights']=[]    # no conventional direct lights in this proof
    a['options']['ambient_irradiance']=[.32,.37,.44]
    a['reviewed_environment']=hdr
    only=copy.deepcopy(a);only.pop('reviewed_environment');only['output_dir']=str(out/'ambient-only')
    reverse=copy.deepcopy(a);reverse['reviewed_environment']['rotation_degrees']+=180.;reverse['output_dir']=str(out/'rotated-probe')
    with Kimo(exe=str(exe),timeout=300.) as k:
        r=k.call(C,**a);rgb,replay=verify_package(k,r,out/'native-dome',plates,m,first=0,rate=(25,1))
        k.call(C,**only);rev=k.call(C,**reverse)
    assert replay['timeline_exact_bit_words']==W*H*3*4
    x=[read(out/'ambient-only'/fname(i),i,(25,1)) for i in range(3)]
    y=[read(out/'rotated-probe'/fname(i),i,(25,1)) for i in range(3)]
    assert np.allclose(r['environment_stats']['spherical_radiance_integral_rgb'],solid_angle_source(q),rtol=2e-14,atol=1e-12)
    assert r['environment_stats']['spherical_radiance_integral_rgb']==rev['environment_stats']['spherical_radiance_integral_rgb']
    totals={key:sum(x['stats']['reviewed_probe'][key] for x in r['frame_stats']) for key in ['foreground_shadow_rays','foreground_blocked_rays','receiver_shadow_rays','receiver_blocked_rays']}
    assert totals['foreground_shadow_rays']>0 and totals['receiver_shadow_rays']>0 and totals['receiver_blocked_rays']>0
    metrics=[]
    for i,u in enumerate(rgb):
        st=r['frame_stats'][i]['stats'];p=plates[i]
        # Verify upper photographed region, nowhere near authored CGI nor
        # optical sheet, not replaced by the HDR dome.
        np.testing.assert_array_equal(u[:14].view('u4'),p[:14].view('u4'))
        untouched=np.all(u.view('u4')==p.view('u4'),axis=-1)
        a0=np.max(abs(u.astype(float)-x[i]),axis=-1);a1=np.max(abs(u.astype(float)-y[i]),axis=-1)
        assert st['unchanged_pixels']==int(untouched.sum()) and (a0>.005).sum()>300 and (a1>.005).sum()>300
        assert st['thin_absorbers']['foreground_shadow_crossings']>0 and st['thin_absorbers']['receiver_shadow_crossings']>0
        metrics.append(dict(frame=i,real_unchanged_plate_pixels=int(untouched.sum()),probe_vs_ambient_changed=int((a0>1e-5).sum()),
            probe_rotation_changed=int((a1>1e-5).sum()),peak_native=float(u[...,:3].max()),native_stats=st))
        display(u).save(out/f'dome-frame-{i}.png')
    report=dict(binary_sha256=sha(exe),source='bellergy / CC0 1.0',source_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
                stock_derivative_sha256=sha(stock),source_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
                lighting='artist-authored probe, no recovered original HDR lighting or exposure',timeline=replay,rays=totals,frames=metrics,
                probe=hdr,environment_stats=r['environment_stats'],ray_plan=r['planned_rays'],traversal_work=r['actual_traversal_work'])
    render_panel(out,x,rgb,y,hdr,report);(out/'proof.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))

if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('--exe',type=Path,required=True);p.add_argument('--stock',type=Path,required=True);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args();run(a.exe.resolve(),a.stock.resolve(),a.out.resolve())

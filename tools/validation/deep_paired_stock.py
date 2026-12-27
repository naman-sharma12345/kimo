#!/usr/bin/env python3
"""Native deep-ID isolation on real CC0 speedboat footage plus authored CGI.

Original video is flat; all depth, foreground occlusion matte, celestial layers
and categorical IDs are synthetic. This proves separation, not depth inference.
Supply a W18+ kimo-mcp binary, the verified clean-rgb16.mkv derivative documented
in STOCK_FOOTAGE_SOURCES.md, and a new output directory. No audio or network used.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

import numpy as np
import OpenEXR as exr

W,H=320,180
PLATE=0x40000001deadbeef
MOON=0x40000002deadbeef
RINGS=0x40000003deadbeef
ROUTE=dict(r='R',g='G',b='B',a='A')
STOCK_SHA="a141bf709f247f846bec6e49d4f7576702e448fe2089607a3fc47749c2615296"


def source_rgb(path):
    if hashlib.sha256(path.read_bytes()).hexdigest()!=STOCK_SHA:
        raise ValueError("recorded lossless CC0 stock derivative hash differs")
    p=subprocess.run(["ffmpeg","-v","error","-threads","1","-i",str(path),"-an","-frames:v","1",
                      "-pix_fmt","rgb48le","-f","rawvideo","pipe:1"],check=True,capture_output=True)
    code=np.frombuffer(p.stdout,dtype="<u2").reshape(H,W,3).astype(np.float64)/65535.
    # Fixed documented display->linear interpretation for this creative plate;
    # not an on-location scene radiance or camera calibration measurement.
    return np.where(code<=.04045,code/12.92,((code+.055)/1.055)**2.4).astype(np.float32)


def author(src, deep):
    yy,xx=np.mgrid[0:H,0:W]+.5
    # An artist's coarse ridge/sea occluder on the first stock frame. Only
    # this depth switch is authored; source color samples stay bit-exact.
    ridge=np.array([(0,54),(39,54),(76,55),(94,57),(109,49),(129,45),(146,40),(161,39),
                    (180,34),(184,34),(195,37),(209,42),(227,49),(242,54),(260,57),
                    (278,57),(292,54),(319,53)])
    front=yy>=np.interp(xx,ridge[:,0],ridge[:,1])
    sx,sy=163.,41.
    dx=(xx-sx);dy=(yy-sy)
    r=np.hypot(dx,dy);theta=np.arctan2(dy,dx)
    radius=30.
    disk=np.clip(radius+.5-r,0,1)
    rim=np.exp(-np.square((r-radius)/1.15))
    corona=.24*np.exp(-np.abs(r-radius)/4.2)*(1+.18*np.cos(theta*9))
    # Nearly opaque pale ochre disk with broad bands of cloud and sunlit rim.
    band=.5+.5*np.sin(dy*.94+.9*np.sin(dx*.13)+.45*np.sin(dy*2.8))
    shade=np.clip(.7-.017*dx-.003*dy,.15,1.35)
    body=(np.array([.48,.255,.15])+band[...,None]*np.array([.18,.13,.085]))*shade[...,None]
    a1=np.clip(.95*disk+.7*rim+corona,0,1)
    c1=body*disk[...,None]*.92+(rim+.7*corona)[...,None]*np.array([1.2,.58,.26])
    # Tilted orbital ribbons; z changes between the front and back halves.
    ang=np.deg2rad(-16.); u=dx*np.cos(ang)+dy*np.sin(ang);v=-dx*np.sin(ang)+dy*np.cos(ang)
    rr=np.hypot(u/56.,v/11.)
    band2=np.exp(-((rr-1)/.05)**2)+.52*np.exp(-((rr-.91)/.025)**2)+.24*np.exp(-((rr-1.12)/.015)**2)
    a2=np.clip(.76*band2,0,.9)
    c2=a2[...,None]*np.array([1.35,.77,.43])
    # Quantize once to written native FLOAT precision before making the oracle.
    a1,c1,a2,c2=[x.astype(np.float32) for x in (a1,c1,a2,c2)]
    valid1=(r<radius+18)
    valid2=(rr>.80)&(rr<1.17)
    z1=3.; z2=np.where(v>0,2.5,3.5)
    arrays={n:np.empty((H,W),dtype=object) for n in ['Z','R','G','B','A','id.low','id.high']}
    expect={name:np.empty((H,W,4),dtype=np.float32) for name in ['full','no_rings','plate']}
    count=0
    for y in range(H):
        for x in range(W):
            s=[(1. if front[y,x] else 5.,PLATE,src[y,x],1.)]
            if valid2[y,x]:s.append((z2[y,x],RINGS,c2[y,x],a2[y,x]))
            if valid1[y,x]:s.append((z1,MOON,c1[y,x],a1[y,x]))
            count+=len(s)
            for i,n in enumerate('RGB'):
                arrays[n][y,x]=np.asarray([p[2][i] for p in s],dtype=np.float32)
            for n,k in [('Z',0),('A',3)]:
                arrays[n][y,x]=np.asarray([p[k] for p in s],dtype=np.float32)
            arrays['id.low'][y,x]=np.asarray([p[1]&0xffffffff for p in s],dtype=np.uint32)
            arrays['id.high'][y,x]=np.asarray([p[1]>>32 for p in s],dtype=np.uint32)
            for name,remove in [('full',set()),('no_rings',{RINGS}),('plate',{RINGS,MOON})]:
                tr=1.;color=np.zeros(3);opacity=0.
                for z, ident, rgb, a in sorted(s,key=lambda sample:sample[0]):
                    if ident in remove: continue
                    color+=tr*rgb.astype(np.float64);opacity+=tr*float(a);tr*=1.-float(a)
                expect[name][y,x]=[*color,opacity]
    channels={n:exr.Channel(n,a,1,1,n.startswith("id.")) for n,a in arrays.items()}
    exr.File({'type':exr.deepscanline,'compression':exr.ZIPS_COMPRESSION,
              'colorInteropID':'lin_rec709_scene'},channels).write(str(deep))
    return expect,count


def panel(out,images,rec):
    from PIL import Image,ImageDraw,ImageFont
    def disp(a):
        x=np.clip(a[:,:,:3],0,1); s=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(s*255)))
    im=Image.new("RGB",(1024,483),"#101620");draw=ImageDraw.Draw(im)
    def label(x,y,v,n=17,col="#f0ede3"):
        draw.text((x,y),v,fill=col,font=ImageFont.load_default(size=n))
    label(22,14,"KIMO  /  DEEP COMPOSITING",14,"#a5c9d0")
    label(20,39,"One original plate. Two independently removable CGI layers.",24)
    for i,(k,title,sub) in enumerate([("full","01   ALL LAYERS","Planet, rings and stock plate"),("no_rings","02   REMOVE RINGS","Planet stays behind the ridge"),("plate","03   KEEP PLATE","Original RGB restored exactly")]):
        x=20+332*i;label(x,89,title,17,"#f7ce90");im.paste(disp(images[k]),(x,119));label(x,309,sub,16)
    label(20,355,"All three IDs have the same lower 32 bits.",22)
    label(20,390,f"{rec['original_pixels_exact']:,} original pixels restored bit-for-bit.  {rec['source_samples']:,} source samples retained.",16,"#b5c9d8")
    label(20,421,"Source: bellergy / CC0. Depth, sky occlusion matte and celestial elements are authored, not captured.",14,"#9cabb6")
    label(20,445,"The previews show a display transform; verification uses the actual native scene-linear FLOAT EXRs.",14,"#9cabb6")
    im.save(out/"paired-deep-stock.png")


def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    scene=out/"authored_deep.exr"
    src=source_rgb(stock);expected,n=author(src,scene)
    images={}; errors={}
    for name,ids,mode in [('full',[],None),('no_rings',[RINGS],'remove'),('plate',[PLATE],'keep')]:
        which=scene
        if mode:
            which=out/(name+'_deep.exr')
            reply=call('mask_deep_ids',source_path=str(scene),path=str(which),id_channel='id.low',id_high_channel='id.high',
                       id_domain='uint64_pair',ids=[f'0x{i:016x}' for i in ids],mode=mode,
                       opacity_channel='A',color_passes=[dict(r='R',g='G',b='B')],compression='zips')
            assert reply['output_deep_samples']==n and reply['all_unmuted_native_bits_preserved']
        flat=out/(name+'.exr')
        call('flatten_deep_exr',source_path=str(which),path=str(flat),source_channels=ROUTE)
        with exr.File(str(flat),separate_channels=True) as f:
            got=np.stack([f.channels()[ch].pixels for ch in 'RGBA'],axis=-1)
        assert got.dtype==np.float32 and got.shape==(H,W,4)
        errors[name]=float(np.max(np.abs(got-expected[name])))
        assert errors[name]<=2e-6,(name,errors[name])
        images[name]=got
    assert np.array_equal(images['plate'][:,:,:3].view(np.uint32),src.view(np.uint32))
    changed=int(np.any(images['full']!=images['no_rings'],axis=2).sum())
    assert changed>200
    rec=dict(original_pixels_exact=W*H,source_samples=n,changed_by_removing_only_rings=changed,max_abs_float_error=errors,
             stock_sha256=STOCK_SHA,source_frame=0,source_credit="bellergy, CC0 1.0",depth_origin="synthetic authored layers and ridge occluder")
    (out/'evidence.json').write_text(json.dumps(rec,indent=2));panel(out,images,rec);return rec


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('kimo_mcp',type=Path);p.add_argument('stock',type=Path);p.add_argument('output',type=Path)
    a=p.parse_args();sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'examples'))
    from mcp_client import Kimo
    with Kimo(exe=str(a.kimo_mcp.resolve())) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.output.resolve()),indent=2))

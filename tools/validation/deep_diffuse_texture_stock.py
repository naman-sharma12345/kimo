#!/usr/bin/env python3
"""Real CC0 ocean receiver and actual Mount Hood static image as controlled
diffuse material reflectance. Native chart, independent original response,
and separate camera-depth scene authored rather than inferred from footage."""
import argparse,json,os,shutil,subprocess,sys,threading
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import chromatic_id_partitions_stock as authored
from deep_diffuse_texture_reference import ROOT,FIRST,TOOL,record,author,texture_author,controls,request,check,sha,optical_finish
from deep_object_sequence_reference import replay
W,H,TW,TH=128,72,96,54
STOCK_SHA=authored.STOCK_SHA;INDICES=authored.INDICES
TEXTURE_SHA="594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6"
TEXTURE_FRAME=24
def tex_stock(path):
    assert sha(path)==TEXTURE_SHA
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(path),"-an","-vf",f"select=eq(n\\,{TEXTURE_FRAME}),scale={TW}:{TH}:flags=lanczos","-fps_mode","passthrough","-frames:v","1","-pix_fmt","rgb48le","-f","rawvideo","-"])
    rgb=np.frombuffer(raw,"<u2").reshape(TH,TW,3).astype(np.float64)/65535.
    return np.where(rgb<=.04045,rgb/12.92,((rgb+.055)/1.055)**2.4).astype(np.float32)
def prep(stock,stock_texture,out):
    authored.W=W;authored.H=H;frames=authored.footage(stock);texels=tex_stock(stock_texture);texture=out/"original-reflectance-texture.exr";texture_author(texture,texels)
    receivers=[];veils=[];backs=[];outside=[];inside=[]
    for i,bg in enumerate(frames):
        yy,xx=np.mgrid[:H,:W];x=xx-(W*.54+1.8*i);y=yy-(H*.51+.3*i)
        angle=.12+.055*i;ca=np.cos(angle);sa=np.sin(angle);qx=ca*x+sa*y;qy=-sa*x+ca*y
        u=qx/(W*.60)+.5;v=qy/(H*.61)+.5
        dist=np.minimum.reduce([u,1-u,v,1-v]);coverage=np.clip(dist*40.,0.,1.)
        rim=np.clip((.035-np.abs(dist+.018))/.018,0.,1.)
        # Another original independent material/volume crosses the chart at
        # different depth; native optical occlusion is not baked into texture.
        fg=np.clip((.032-np.abs((yy-H*.52)/H+.25*(xx-W*.5)/H))/.018,0,1)*np.clip((.57-np.abs((xx-W*.5)/H))/.09,0,1)
        grid=[]
        for p in range(W*H):
            a,b=divmod(p,W);rgb=tuple(float(t) for t in bg[a,b])
            row=[record(9.,9.,(1.,)*4,rgb,3,(np.nan,-100.),(0.,0.,0.),(0.,0.,0.),salt=p)]
            f=float(coverage[a,b]);border=float(rim[a,b]);front=float(fg[a,b])
            if border>.008:
                row.append(record(1.75,1.75,(border,)*4,tuple(border*z for z in (.12,.52,.65)),1,(np.nan,-100.),(0.,)*3,(0.,)*3,salt=p+10))
            if front>.008:
                row.append(record(1.,3.,tuple(front*t for t in (.45,.16,.07,.35)),tuple(front*t for t in (.025,.16,.23)),1,(np.nan,-1.),(0.,)*3,(0.,)*3,salt=p+20))
            if f>.008:
                uc=float(u[a,b]);vc=float(v[a,b])
                U=float(np.float32(round(uc*(TW-1)*65536)/65536));V=float(np.float32(round(vc*(TH-1)*65536)/65536))
                # Explicit independently recorded diagonal associated diffuse
                # response. Original material is an authored matte checker,
                # not a recovered old photograph or inferred reflectance.
                checker=(int(uc*10.)+int(vc*6.))%2
                old=np.array((.12,.055,.018) if checker else (.29,.135,.04),np.float32)
                if uc<.16:old[1]=0.
                shade=f*(.88+.22*np.cos(vc*5.-.4*i))
                k=np.array((shade,shade*.93,shade*.84),np.float32)
                glare=f*(.055*np.exp(-((vc-.18)/.12)**2)+.035*np.exp(-((uc-.87)/.07)**2))
                fill=np.array((glare*.35,glare*.7,glare),np.float32)
                d=(old.astype(np.float64)*k.astype(np.float64)).astype(np.float32)
                beauty=(d.astype(np.float64)+fill.astype(np.float64)).astype(np.float32)
                z=2.5 if uc<.55 else 3.5
                row.append(record(z,z,(f*.97,f*.96,f*.94,f),beauty,0,(U,V),old,k,fill,salt=p+30))
            grid.append(row)
        receiver=out/f"receiver-{i}.exr";author(receiver,grid,i,W,H);receivers.append(receiver)
        veil,back=controls(out,i,W,H,bg);veils.append(veil);backs.append(back)
        outside.append(coverage<=.008);inside.append(coverage>.9)
    return frames,texels,receivers,texture,veils,backs,outside,inside
def race(call,receivers,texture,out,kind):
    collision=kind=="destination";is_texture=kind=="texture";label="competing-destination" if collision else ("late-static-texture" if is_texture else "late-original-receiver")
    source=texture if is_texture else receivers[0];p=out/(label+"-copy.exr");shutil.copyfile(source,p)
    rr=list(receivers);tt=texture
    if is_texture:tt=p
    else:rr[0]=p
    raw=p.read_bytes();stamp=p.stat();dest=out/label;stop=threading.Event();acted=threading.Event();fail=[]
    def alter():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:dest.mkdir();(dest/"other-master").write_bytes(b"other studio master")
                else:
                    b=bytearray(raw);b[-1]^=1;p.write_bytes(b);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert p.stat().st_size==stamp.st_size and p.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:fail.append(str(e))
    before=call("get_project");hist=call("history_list");args=request(rr,tt,dest,W,H,TW,TH);th=threading.Thread(target=alter);th.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("native material retexture published after late source/destination change")
    finally:
        stop.set();th.join()
        if not collision:p.write_bytes(raw);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not fail and sha(p)==sha(source)
    assert call("get_project")==before and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
    if collision:assert list(dest.iterdir())==[dest/"other-master"] and (dest/"other-master").read_bytes()==b"other studio master"
    else:assert not dest.exists()
    return True
def panel(path,frames,texels,old,new):
    im=Image.new("RGB",(1200,1265),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a,size=(384,216)):
        v=np.clip(a[:,:,:3],0.,1.);e=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(e*255))).resize(size,Image.Resampling.LANCZOS)
    text(16,8,"KIMO / REVIEWED NATIVE DEEP UV DIFFUSE MATERIAL RETEXTURE",15,"#82cec8")
    text(16,34,"Replace original surface material with a separately reviewed real texture",23)
    im.paste(disp(texels,(256,144)),(16,75))
    text(290,97,"Actual CC0 Mount Hood texture (controlled reflectance image)",23)
    text(290,133,"Original renderer records exact UV chart, original albedo and independent diffuse response.",15)
    text(290,162,"Native original opacity, depth, ID, other light contributions and foreground retained.",15)
    for y,s in [(232,"Actual ocean camera backgrounds"),(468,"Native original diffuse material and optical finish"),(704,"Native revised material and exact optical finish through original foreground"),(940,"Actual original-minus-new absolute RGB difference (display only)")]:
        text(16,y,s,16,"#e7cd96" if y>232 else "#cddde5")
    for i,(a,b,c) in enumerate(zip(frames,old,new,strict=True)):
        for y,v in [(252,a),(488,b),(724,c),(960,abs(b[:,:,:3]-c[:,:,:3]))]:im.paste(disp(v),(16+396*i,y))
    text(16,1200,"Stock: Aerial Shot Of Sea With Speedboat / bellergy; Mt Hood Aerial View / Pastelitodepapa; CC0 1.0.",13,"#a8b9c5")
    text(16,1223,"Source material/geometry/depth/response explicitly authored. No inferred BRDF, indirect light or captured deep geometry.",13,"#a8b9c5")
    im.save(path)
def run(call,stock,stock_tex,out):
    out.mkdir(parents=True,exist_ok=False)
    frames,texels,receivers,texture,veils,backs,outside,inside=prep(stock,stock_tex,out)
    prior={p:sha(p) for p in receivers+veils+backs+[texture]}
    dest=out/"native-retexture";r=call(TOOL,**request(receivers,texture,dest,W,H,TW,TH));metrics,edited,old_rows,new_rows,_=check(r,dest,receivers,texture)
    old_r,old_p,old_m=optical_finish(call,receivers,veils,backs,old_rows,out/"native-old-finish",W,H)
    new_dest=out/"native-new-finish";new_r,new_p,new_m=optical_finish(call,edited,veils,backs,new_rows,new_dest,W,H)
    unchanged=[];changed=[];inside_changed=[]
    for old,new,mask,core in zip(old_p,new_p,outside,inside,strict=True):
        diff=np.any(old[:,:,:3].view(np.uint32)!=new[:,:,:3].view(np.uint32),axis=2)
        assert not diff[mask].any() and diff.sum()>1000 and np.count_nonzero(diff&core)>1000
        unchanged.append(int(mask.sum()));changed.append(int(diff.sum()));inside_changed.append(int(np.count_nonzero(diff&core)))
    assert all(sha(p)==h for p,h in prior.items())
    metrics.update(stock_sha256=STOCK_SHA,license="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),
        static_texture_stock_sha256=TEXTURE_SHA,static_texture_license="Mt Hood Aerial View / Pastelitodepapa / CC0 1.0",static_texture_frame=TEXTURE_FRAME,
        exact_outside_pixels=unchanged,changed_pixels=changed,core_retextured_pixels=inside_changed,
        native_original_camera_finish=old_m,native_retexture_camera_finish=new_m,late_receiver_refused=race(call,receivers,texture,out,"receiver"),
        late_static_texture_refused=race(call,receivers,texture,out,"texture"),competing_destination_preserved=race(call,receivers,texture,out,"destination"),
        native_camera_timeline_replay_words=replay(call,new_dest/"beauty",{"package":new_r["package"]["manifest"]["beauty"]},new_p,out,W,H),
        scope="real stock controlled material texture and camera original backing, independent artist-authored native UV chart, original albedo, unit diffuse response, opacity and foreground depth; no inferred reflectance, BRDF, lighting or recovered stock geometry")
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipts.json").write_text(json.dumps({"retexture":r,"old_finish":old_r,"new_finish":new_r},indent=2))
    panel(out/"native-deep-diffuse-texture-stock.png",frames,texels,old_p,new_p);return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--texture-stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.texture_stock.resolve(),a.out.resolve()),indent=2))

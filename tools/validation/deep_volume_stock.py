#!/usr/bin/env python3
"""Reusable deep emission/absorption volumes composited against actual CC0
stock, separately authored hero plates at physical depths and independent
holdout. Full native word oracle, continuous-reference quantization,
late original/staging/destination races and verified timeline replay."""
import argparse,json,os,shutil,sys,threading
from pathlib import Path
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
import chromatic_id_partitions_stock as authored
from deep_volume_reference import ROOT,FIRST,TOOL,JOIN,source,cfg,field_author,request,check_volume,tag,hero_author,joint_request,check_joint,sha,replay,SDK_DEEP_STATE
from chromatic_finish_reference import write_background
W,H=96,54
GRID=dict(dimensions=[12,8,6],origin_ticks=[-24,-16,24],cell_ticks=[4,4,4],position_shift=3)
STOCK_SHA=authored.STOCK_SHA;INDICES=authored.INDICES
def moving_field(c,i):
    nx,ny,nz=c["grid"]["dimensions"];zz,yy,xx=np.mgrid[:nz,:ny,:nx]
    # Actual authored camera-space voxel centres in metres. Two moving
    # spatially distinct luminous/emitting gas plumes and absorptive
    # material, never inferred from flat stock pixels.
    x=(GRID["origin_ticks"][0]+(xx+.5)*GRID["cell_ticks"][0])/8.
    y=(GRID["origin_ticks"][1]+(yy+.5)*GRID["cell_ticks"][1])/8.
    z=(GRID["origin_ticks"][2]+(zz+.5)*GRID["cell_ticks"][2])/8.
    a=np.exp(-((x+.62-.28*i-.29*np.sin(z*1.4))/.72)**2-((y-.45*np.sin(z*1.7+.4*i))/.63)**2-((z-4.65)/1.0)**2)
    b=np.exp(-((x-.68+.1*i-.4*np.cos(z*1.8))/.9)**2-((y+.31-.29*np.cos(z*1.8+.2*i))/.75)**2-((z-5.05)/1.15)**2)
    f=np.maximum(a,b)
    active=f>.055
    result=np.zeros((*x.shape,7),np.float32)
    # The field stores per-metre independent general and RGB coefficients.
    # The alpha channel does not substitute for physically colored loss.
    for k,val in enumerate((.5*a+.38*b,.2*a+.82*b,.65*a+.32*b,.92*a+.18*b,
                            2.5*a+.12*b,.42*a+.80*b,.045*a+2.1*b)):
        result[:,:,:,k]=np.where(active,val,0.).astype(np.float32)
    # A sparse pure emission component and signed HDR witness remain
    # physically admitted; the screen-visible display is color-managed.
    special=(a>.65)&(zz==1);result[special,1]=0.;result[special,4]=2.3
    signed=(b>.65)&(zz==4)&(yy==4);result[signed,5]=-.12
    return result
def plate_rows(c,i):
    hero=[];veil=[]
    yy,xx=np.mgrid[:H,:W]
    u=(xx-W*.50-2*i)/H;v=(yy-H*.47)/H
    # Independently authored geometric "orb" and line that passes through
    # the gas. Different depth controls show front/inside/behind visibility.
    r=np.hypot(u,v);ring=np.abs(r-.18)<.025
    bridge=(np.abs(v+.28*u)<.018)&(abs(u)<.38)
    hold=(abs(u-.06+.035*i)<.065)&(r<.33)
    for p in range(H*W):
        a=[];h=[]
        if ring.flat[p]:
            depth=2.5 if u.flat[p]<-.05 else 4.5 if u.flat[p]<.08 else 6.5
            a.append((depth,depth,1.,1.,1.,1.,.12,.75,1.6))
        if bridge.flat[p]:
            depth=4.25 if v.flat[p]>0 else 5.25
            a.append((depth,depth,.72,.85,.9,.82,.62,.15,.05))
        if hold.flat[p]:h.append((3.75,5.25,.62,.32,.12,.48,0.,0.,0.))
        hero.append(a);veil.append(h)
    return hero,veil
def prepare(stock,out):
    authored.W=W;authored.H=H
    frames=authored.footage(stock);c=cfg(W,H,GRID,7);fields=[];backs=[];hero=[]
    for i,bg in enumerate(frames):
        f=out/f"volume-field-{i}.kdvol";field_author(f,c,FIRST+i,moving_field(c,i));fields.append(f)
        fl=out/f"hero-{i}.exr";ve=out/f"holdout-{i}.exr";r,h=plate_rows(c,i)
        hero_author(fl,r,"Flare",c,i);hero_author(ve,h,"Veil",c,i);hero.append(dict(Flare=fl,Veil=ve))
        b=out/f"stock-{i}.exr";write_background(b,bg,np.ones((H,W),np.float32),attrs=tag(i));backs.append(b)
    return c,fields,hero,backs
def race(call,c,fields,out,kind):
    p=out/(kind+"-original.kdvol");shutil.copyfile(fields[0],p);raw=p.read_bytes();stamp=p.stat()
    ss=[p,*fields[1:]];dest=out/("race-"+kind);stop=threading.Event();acted=threading.Event();errors=[]
    def interfere():
        try:
            while not stop.wait(.0007):
                ff=list(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr"))
                if not ff:continue
                stage=ff[0].parent
                if kind=="destination":
                    dest.mkdir();(dest/"prior-master").write_bytes(b"unrelated previous master")
                elif kind=="source":
                    b=bytearray(raw);b[-1]^=1;p.write_bytes(b);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert p.stat().st_size==stamp.st_size and p.stat().st_mtime_ns==stamp.st_mtime_ns
                elif kind=="source-identity":
                    q=p.with_suffix(".replace");q.write_bytes(raw);os.utime(q,ns=(stamp.st_atime_ns,stamp.st_mtime_ns));os.replace(q,p)
                elif kind=="extra":(stage/"unexpected").write_bytes(b"not reviewed")
                elif kind=="symlink":os.symlink(fields[0],stage/"unexpected-link")
                elif kind=="staged-frame":
                    target=stage/f"frame_{FIRST:08}.exr";data=bytearray(target.read_bytes());st=target.stat();data[-1]^=1
                    target.write_bytes(data);os.utime(target,ns=(st.st_atime_ns,st.st_mtime_ns))
                    assert target.stat().st_size==st.st_size and target.stat().st_mtime_ns==st.st_mtime_ns
                else:raise ValueError(kind)
                acted.set();return
        except Exception as e:errors.append(str(e))
    before=call("get_project");history=call("history_list");q=request(c,ss,dest)
    t=threading.Thread(target=interfere);t.start()
    try:
        try:call(TOOL,**q)
        except RuntimeError as e:
            needles={"destination":("without overwrite","destination exists"),
                     "source":("original field changed before publication","field actual bytes changed","chromatic file changed during full verification"),
                     "source-identity":("physical file identity changed","physical original consumed handle identity changed"),
                     "extra":("stage unexpected member",),"symlink":("stage unexpected member",),
                     "staged-frame":("staged native/receipt SHA changed","chromatic file changed during full verification",)}[kind]
            assert any(n in str(e) for n in needles),(kind,e)
        else:raise AssertionError("published after actual conflicting late change: "+kind)
    finally:
        stop.set();t.join()
        p.write_bytes(raw);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not errors,(kind,acted.is_set(),errors)
    assert call("get_project")==before and call("history_list")==history and sha(p)==sha(fields[0])
    assert not list(out.glob(".kimo-deep-delivery-*"))
    if kind=="destination":assert list(dest.iterdir())==[dest/"prior-master"] and (dest/"prior-master").read_bytes()==b"unrelated previous master"
    else:assert not dest.exists()
    return True
def make_panel(path,pics,stock,mask,metrics):
    # No modifications to native files. Display-only bounded Reinhard + sRGB.
    def img(rgb):
        rgb=np.maximum(rgb,0.);x=rgb/(1.+rgb);x=np.where(x<=.0031308,x*12.92,1.055*x**(1/2.4)-.055)
        return Image.fromarray(np.round(np.clip(x,0,1)*255).astype(np.uint8),"RGB").resize((480,270),Image.Resampling.NEAREST)
    panel=Image.new("RGB",(1480,680),(14,18,26));dr=ImageDraw.Draw(panel)
    try:
        title=ImageFont.truetype("DejaVuSans-Bold.ttf",27);font=ImageFont.truetype("DejaVuSans.ttf",18)
    except OSError:title=font=ImageFont.load_default()
    dr.text((20,12),"KIMO  |  Reusable unculled native deep volume + separately authored hero geometry",font=title,fill=(232,238,247))
    for i in range(3):
        x=10+i*490
        panel.paste(img(stock[i]),(x,62));panel.paste(img(pics[i][:,:,:3]),(x,368))
        dr.text((x+8,337),f"Original actual CC0 stock  •  frame {INDICES[i]}",font=font,fill=(190,200,212))
        dr.text((x+8,642),f"Native deep composite  •  exact depth visibility",font=font,fill=(218,229,242))
    dr.text((20,42),"Authored physical 3D gas field, not recovered depth from the footage. Display transform only.",font=font,fill=(169,191,211))
    panel.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False);c,fields,hero,backs=prepare(stock,out)
    original={p:sha(p) for p in [*fields,*backs,*[p for x in hero for p in x.values()]]}
    d=out/"native-volume";ret=call(TOOL,**request(c,fields,d));native,rows,continuous=check_volume(ret,d,c,fields)
    src=[dict(x,Core=d/f"frame_{FIRST+i:08}.exr") for i,x in enumerate(hero)]
    jd=out/"deep-joint";jr=call(JOIN,**joint_request(c,src,backs,jd));joint,pics,outside,stock_rgb=check_joint(jr,jd,c,src,backs,continuous)
    assert native["native_records"]>3000 and native["empty_rays"]>100 and joint["changed_pixels"]>1000 and joint["outside_pixels"]>100
    assert joint["partial_depth_hero_pixels"]>10
    for p in [*d.rglob("*"),*jd.rglob("*")]:
        if p.is_file():original[p]=sha(p)
    child=jr["package"]["manifest"]["beauty"];br=dict(package=child)
    # W32 nested beauty receipt is the standard verified timeline package.
    replay_words=replay(call,jd/"beauty",br,pics,out,W,H)
    kinds=["source","source-identity","destination","extra","staged-frame"]+(["symlink"] if os.name=="posix" else [])
    races={n:race(call,c,fields,out,n) for n in kinds}
    # Native unculled sample lists are not ordinary timeline RGBA.
    track=call("add_track")["track_id"];project=call("get_project");history=call("history_list")
    try:call("ingest_verified_exr_sequence",directory=str(d),manifest_sha256=sha(d/"manifest.json"),track_id=track,record_start_frame=0)
    except RuntimeError as e:assert "invalid EXR sequence manifest" in str(e),e
    else:raise AssertionError("deep native volume was accepted as ordinary RGBA")
    assert call("get_project")==project and call("history_list")==history
    assert all(sha(p)==h for p,h in original.items())
    panel=out/"native-deep-volume-stock.png";make_panel(panel,pics,stock_rgb,outside,joint)
    evidence=dict(sdk=exr.__version__,sdk_deep_state=SDK_DEEP_STATE,native_unflattened_rejected_as_timeline_picture=True,stock={"sha256":STOCK_SHA,"license":"CC0","indices":INDICES,"authored_physical_field_not_captured_depth":True},
        native=native,joint=joint,exact_timeline_and_reload_rgba_words=replay_words,actual_races=races,display_panel_sha256=sha(panel))
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));return evidence
if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--mcp",type=Path,required=True);ap.add_argument("--stock",type=Path,required=True);ap.add_argument("--out",type=Path,required=True);a=ap.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

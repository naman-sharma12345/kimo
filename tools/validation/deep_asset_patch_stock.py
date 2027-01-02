#!/usr/bin/env python3
"""Actual licensed CC0 backing as explicitly authored unculled camera
deep original. Asset version changes only its own original renderer records;
independent source raw and 200-digit optical audits test native shot turnover."""
import argparse,json,os,shutil,sys,threading
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import chromatic_id_partitions_stock as authored
from deep_asset_patch_reference import ROOT,FIRST,TOOL,BASE_ROLE,DONOR_ROLE,record,author,controls,request,check,sha,optical_finish
from deep_object_sequence_reference import replay
W,H=128,72
STOCK_SHA=authored.STOCK_SHA;INDICES=authored.INDICES
def prep(stock,out):
    authored.W=W;authored.H=H;frames=authored.footage(stock)
    bases=[];donors=[];veils=[];backs=[];masks=[];reveal=[];newonly=[]
    for i,bg in enumerate(frames):
        y,x=np.mgrid[:H,:W];u=(x-W*.35-1.5*i)/H;v=(y-H*.54)/H
        # Version A: amber tapered emissive curved conduit and core disk.
        r=np.hypot(u,v);r2=np.hypot(u*1.15,v*1.15)
        old_glow=np.clip((.052-np.abs(r-.245))/.033,0,1)*(.7+.3*np.cos(np.arctan2(v,u)*4+i*.2))
        old_core=np.clip((.185-r2)/.05,0,1)*.9
        # Version B independently authored at changed image location and
        # depth, new colored ring and interior volume, not a translated cutout.
        a=(x-W*.65+2.*i)/H;b=(y-H*.46-1.5*i)/H
        aa=.86*a+.51*b;bb=-.51*a+.86*b;d=np.hypot(aa,bb/.62)
        theta=np.arctan2(bb/.62,aa)
        new_ring=np.clip((.049-np.abs(d-.28))/.03,0,1)*(.75+.25*np.sin(theta*5+.3*i))
        new_core=np.clip((.235-d)/.052,0,1)*(.8+.15*np.cos(theta*3))
        # Unselected independently rendered foreground with identical low
        # ID word to hero but distinct full identity, kept in both versions.
        fg=np.clip((.033-np.abs(v+.31*(x-W*.5)/H+.03))/.020,0,1)*np.clip((.55-abs((x-W*.5)/H))/.09,0,1)
        bg_mask=(old_glow>.008)|(old_core>.008)
        dn_mask=(new_ring>.008)|(new_core>.008)
        bases_grid=[];donor_grid=[]
        for j in range(H*W):
            yy,xx=divmod(j,W);rgb=tuple(float(t) for t in bg[yy,xx])
            base=[record(9.,9.,(1.,)*4,rgb,3,j+i*10000)]
            donor=[];f=float(fg[yy,xx]);og=float(old_glow[yy,xx]);oc=float(old_core[yy,xx])
            nr=float(new_ring[yy,xx]);nc=float(new_core[yy,xx])
            def weighted(z,zb,t,opacity,col,id_,salt):
                return record(z,zb,tuple(t*k for k in opacity),tuple(t*k for k in col),id_,salt)
            if og>.008:base.append(weighted(2.,3.5,og,(.36,.56,.72,.53),(1.6,.31,.035),0,j+11))
            if f>.008:base.append(weighted(3.,3.,f,(.77,.32,.16,.65),(.12,.6,.77),1,j+29))
            if oc>.008:base.append(weighted(4.,5.5,oc,(.21,.55,.68,.6),(.29,.12,.04),2,j+31))
            if nr>.008:donor.append(weighted(1.5 if aa[yy,xx]<0 else 4.,3.5 if aa[yy,xx]<0 else 6.,nr,(.45,.22,.075,.46),(.045,.70,1.75),0,j+51))
            if nc>.008:donor.append(weighted(2.5,5.5,nc,(.72,.24,.10,.42),(.06,.12,.29),2,j+71))
            # Existing unselected original stock record is retained even when
            # old opaque/partially opaque selected geometry would cover it.
            bases_grid.append(base);donor_grid.append(donor)
        bpath=out/f"base-{i}.exr";dpath=out/f"donor-{i}.exr"
        author(bpath,bases_grid,BASE_ROLE,i,W,H);author(dpath,donor_grid,DONOR_ROLE,i,W,H)
        veil,back=controls(out,i,W,H,bg);bases.append(bpath);donors.append(dpath);veils.append(veil);backs.append(back)
        masks.append(~(bg_mask|dn_mask));reveal.append(bg_mask&~dn_mask&(fg<=.008));newonly.append(dn_mask&~bg_mask)
    return frames,bases,donors,veils,backs,masks,reveal,newonly
def race(call,bases,donors,out,kind):
    collision=kind=="destination";is_donor=kind=="donor"
    label="competing-destination" if collision else ("late-original-donor" if is_donor else "late-original-base")
    source=donors[0] if is_donor else bases[0];p=out/(label+"-copy.exr");shutil.copyfile(source,p)
    bb=list(bases);dd=list(donors)
    if is_donor:dd[0]=p
    else:bb[0]=p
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
    before=call("get_project");hist=call("history_list");args=request(bb,dd,dest,W,H);t=threading.Thread(target=alter);t.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("native replacement published after late source/destination change")
    finally:
        stop.set();t.join()
        if not collision:p.write_bytes(raw);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not fail and sha(p)==sha(source)
    assert call("get_project")==before and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
    if collision:assert list(dest.iterdir())==[dest/"other-master"] and (dest/"other-master").read_bytes()==b"other studio master"
    else:assert not dest.exists()
    return True
def panel(path,frames,old,new):
    im=Image.new("RGB",(1200,1065),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a):
        v=np.clip(a[:,:,:3],0.,1.);e=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(e*255))).resize((384,216),Image.Resampling.LANCZOS)
    text(16,8,"KIMO / SELECTIVE NATIVE DEEP RENDER VERSION TURNOVER",15,"#82cec8")
    text(16,34,"Swap only a re-rendered asset while retaining the original deep world",23)
    for y,s in [(74,"Actual original CC0 ocean footage (controlled unculled camera-deep backing)"),(310,"Native original base finish with asset version A and independent foreground"),(546,"Native selective replacement and exact new camera optical finish"),(782,"Actual absolute old-minus-new RGB difference (display only)")]:
        text(16,y,s,16,"#e7cd96" if y>74 else "#cddde5")
    for i,(a,b,c) in enumerate(zip(frames,old,new,strict=True)):
        for y,v in [(94,a),(330,b),(566,c),(802,abs(b[:,:,:3]-c[:,:,:3]))]:im.paste(disp(v),(16+396*i,y))
    text(16,1038,"Original camera depth/IDs and both independent asset versions explicitly authored; Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0.",13,"#a8b9c5")
    im.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    frames,bases,donors,veils,backs,outside,reveal,newonly=prep(stock,out)
    assert len({sha(p) for p in bases})==len(bases)
    prior={p:sha(p) for p in bases+donors+veils+backs}
    dest=out/"native-patch";r=call(TOOL,**request(bases,donors,dest,W,H))
    metrics,edited,old_rows,new_rows=check(r,dest,bases,donors)
    old_r,old_p,old_m=optical_finish(call,bases,veils,backs,old_rows,out/"native-old-finish",W,H)
    new_dest=out/"native-new-finish";new_r,new_p,new_m=optical_finish(call,edited,veils,backs,new_rows,new_dest,W,H)
    unchanged=[];changed=[];revealed=[];appeared=[]
    for bg,a,b,mask,removed,added in zip(frames,old_p,new_p,outside,reveal,newonly,strict=True):
        diff=np.any(a[:,:,:3].view(np.uint32)!=b[:,:,:3].view(np.uint32),axis=2)
        assert not diff[mask].any() and diff.sum()>1000
        assert np.array_equal(bg[removed].view(np.uint32),b[:,:,:3][removed].view(np.uint32))
        assert np.count_nonzero(diff&removed)>250 and np.count_nonzero(diff&added)>250
        unchanged.append(int(mask.sum()));changed.append(int(diff.sum()));revealed.append(int(np.count_nonzero(diff&removed)));appeared.append(int(np.count_nonzero(diff&added)))
    assert all(sha(p)==h for p,h in prior.items())
    metrics.update(stock_sha256=STOCK_SHA,license="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),
        exact_outside_pixels=unchanged,changed_pixels=changed,exact_revealed_stock_pixels=revealed,new_visible_asset_pixels=appeared,
        native_original_camera_finish=old_m,native_replacement_camera_finish=new_m,late_base_refused=race(call,bases,donors,out,"base"),
        late_donor_refused=race(call,bases,donors,out,"donor"),competing_destination_preserved=race(call,bases,donors,out,"destination"),
        native_camera_timeline_replay_words=replay(call,new_dest/"beauty",{"package":new_r["package"]["manifest"]["beauty"]},new_p,out,W,H),
        scope="actual CC0 stock controlled independently authored unculled camera-deep backing and original artist asset versions; no inferred hidden photograph geometry, scene lighting update or recovered camera depth")
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipts.json").write_text(json.dumps({"patch":r,"old_finish":old_r,"new_finish":new_r},indent=2))
    panel(out/"native-deep-asset-patch-stock.png",frames,old_p,new_p);return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

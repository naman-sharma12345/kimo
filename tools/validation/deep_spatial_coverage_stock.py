#!/usr/bin/env python3
"""Actual licensed CC0 higher-resolution backing and independently authored
masks on fine crossed native material/holdout structures. Compare actual
native correlated resolve against independent complete micro-ray optics and
deliberately wrong per-pixel effective-coverage approximations."""
import argparse,json,os,shutil,sys,threading
from fractions import Fraction
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import chromatic_id_partitions_stock as authored
from deep_spatial_coverage_reference import ROOT,FIRST,TOOL,LAYERS,rec,author,backing_author,request,check,sha,rounded
from deep_object_sequence_reference import replay
W,H=96,54
STOCK_SHA=authored.STOCK_SHA;INDICES=authored.INDICES
def pack(mask):
    v=mask.reshape(H,4,W,4).transpose(0,2,1,3).reshape(H,W,16)
    return (v.astype(np.uint32)*(1<<np.arange(16,dtype=np.uint32))).sum(axis=2,dtype=np.uint32)
def exact_backing_mean(a):
    # Independently average actual original highres native RGB FLOAT samples
    # in each single logical lowres output pixel. No lowres source is used.
    lanes=a.reshape(H,4,W,4,3).transpose(0,2,1,3,4).reshape(H,W,16,3)
    result=np.empty((H,W,3),np.float32)
    for y in range(H):
        for x in range(W):
            for k in range(3):
                q=sum(Fraction(float(v)) for v in lanes[y,x,:,k])/16
                result[y,x,k]=rounded(q)
    return result
def prep(stock,out):
    authored.W=W*4;authored.H=H*4;frames=authored.footage(stock)
    backgrounds=[];sources=[];outside=[]
    yy,xx=np.mgrid[:H*4,:W*4];x=(xx+.5)/4;y=(yy+.5)/4
    for i,bg in enumerate(frames):
        # Explicit native 4x4 camera sample-center geometry. Fine outline
        # strands share some sample positions, miss others, and intersect at
        # different depths. Actual per-covered-lane original coefficients are
        # unaveraged; all antialiasing is from original native masks.
        u=(x-W*.45-.7*i)/H;v=(y-H*.51)/H
        r=np.hypot(u,v);angle=np.arctan2(v,u)
        amber=np.abs(r-.29)<(.010+.004*np.cos(5*angle+.35*i))
        amber2=(np.abs(r-.242)<.0038)&(np.sin(angle*6+.3*i)>.1)
        gu=.87*(u-.07)+.493*(v+.04);gv=-.493*(u-.07)+.87*(v+.04)
        ell=np.hypot(gu,gv/.62);theta=np.arctan2(gv/.62,gu)
        cyan=np.abs(ell-.33)<(.010+.004*np.sin(4*theta+.15*i))
        # Mostly aligned near-identical native secondary curve at different
        # depth, including deliberately coincident/offset coverage at edges.
        near=np.abs(r-.29-.004*np.sin(angle*3+.2*i))<.011
        mesh=(np.abs(v+.48*u-.05)<.010)&(abs(u)<.46)
        haze=(ell<.28)&(ell>.23)&(np.cos(theta*5+.25*i)>.25)
        aa,bb,cc,dd,ee,ff=(pack(z) for z in (amber,amber2,cyan,near,mesh,haze))
        rows={n:[] for n in LAYERS}
        for j in range(H*W):
            p,q,s,t,m,z=(int(a.flat[j]) for a in (aa,bb,cc,dd,ee,ff))
            core=[];flare=[];veil=[]
            if p:core.append(rec(1.,1.,(1.,)*4,(1.3,.29,.035),0,p))
            if q:core.append(rec(2.,4.,(.35,.6,.85,.4),(.7,.12,.025),2,q))
            if s:flare.append(rec(3.,3.,(1.,)*4,(.045,.87,1.45),1,s))
            if t:flare.append(rec(4.,4.,(1.,)*4,(.04,.48,.9),3,t))
            if m:veil.append(rec(1.5,1.5,(.62,.28,.1,.5),(0.,)*3,1,m))
            if z:veil.append(rec(2.,5.,(.65,.25,.1,.35),(0.,)*3,2,z))
            rows["Core"].append(core);rows["Flare"].append(flare);rows["Veil"].append(veil)
        paths={}
        for n in LAYERS:
            p=out/f"{n}-{i}.exr";author(p,rows[n],n,i,W,H);paths[n]=p
        b=out/f"highres-back-{i}.exr";backing_author(b,bg,i,alpha=bool(i%2));backgrounds.append(b);sources.append(paths)
        outside.append((aa|bb|cc|dd|ee|ff)==0)
    return frames,sources,backgrounds,outside
def race(call,sources,backs,out,kind):
    collision=kind=="destination";is_back=kind=="backing"
    label="competing-destination" if collision else ("late-original-highres-backing" if is_back else "late-original-masked-plate")
    source=backs[0] if is_back else sources[0]["Core"];p=out/(label+"-copy.exr");shutil.copyfile(source,p)
    ss=[dict(s) for s in sources];bb=list(backs)
    if is_back:bb[0]=p
    else:ss[0]["Core"]=p
    raw=p.read_bytes();stamp=p.stat();dest=out/label;stop=threading.Event();acted=threading.Event();fail=[]
    def alter():
        try:
            while not stop.wait(.001):
                if not any(out.glob(f".kimo-deep-delivery-*/frame_{FIRST+1:08}.exr")):continue
                if collision:dest.mkdir();(dest/"other-master").write_bytes(b"other original studio master")
                else:
                    b=bytearray(raw);b[-1]^=1;p.write_bytes(b);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
                    assert p.stat().st_size==stamp.st_size and p.stat().st_mtime_ns==stamp.st_mtime_ns
                acted.set();return
        except Exception as e:fail.append(str(e))
    before=call("get_project");history=call("history_list");args=request(ss,bb,dest,W,H)
    t=threading.Thread(target=alter);t.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:assert ("without overwrite" if collision else "original bytes changed before shot publication") in str(e),e
        else:raise AssertionError("native spatial coverage published after late source/destination change")
    finally:
        stop.set();t.join()
        if not collision:p.write_bytes(raw);os.utime(p,ns=(stamp.st_atime_ns,stamp.st_mtime_ns))
    assert acted.is_set() and not fail and sha(p)==sha(source)
    assert call("get_project")==before and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
    if collision:assert list(dest.iterdir())==[dest/"other-master"] and (dest/"other-master").read_bytes()==b"other original studio master"
    else:assert not dest.exists()
    return True
def late_child_race(call,sources,backs,out,kind):
    # The ordinary beauty child has completed its own private atomic rename
    # when this path becomes visible, but the outer combined package has NOT
    # been published. Mutate that private child (or outer finite membership)
    # and demand outer refusal rather than trusting the earlier child receipt.
    label="late-stage-"+kind;dest=out/label;stop=threading.Event();acted=threading.Event();errors=[]
    def alter():
        try:
            while not stop.wait(.001):
                pp=list(out.glob(".kimo-deep-delivery-*/beauty/provenance.json"))
                if not pp:continue
                p=pp[0]
                if kind=="child-provenance":
                    raw=p.read_bytes();st=p.stat();v=bytearray(raw);v[-1]^=1;p.write_bytes(v);os.utime(p,ns=(st.st_atime_ns,st.st_mtime_ns))
                    assert p.stat().st_size==st.st_size and p.stat().st_mtime_ns==st.st_mtime_ns
                elif kind=="child-extra":(p.parent/"unreviewed-extra").write_bytes(b"not in reviewed child")
                elif kind=="child-symlink":os.symlink(sources[0]["Core"],p.parent/"unreviewed-symlink")
                else:(p.parent.parent/"unreviewed-parent-extra").write_bytes(b"not in reviewed parent")
                acted.set();return
        except FileNotFoundError as e:errors.append(str(e))
        except Exception as e:errors.append(str(e))
    before=call("get_project");history=call("history_list");old={p:sha(p) for p in [*backs,*[p for r in sources for p in r.values()]]}
    args=request(sources,backs,dest,W,H);thread=threading.Thread(target=alter);thread.start()
    try:
        try:call(TOOL,**args)
        except RuntimeError as e:
            if kind=="child-provenance":
                assert any(v in str(e) for v in ("nested ordinary beauty manifest changed","package member changed before publication","chromatic file changed during full verification")),e
            elif kind=="parent-extra":assert "staged parent has an unexpected member" in str(e),e
            else:assert "staged beauty child has an unexpected member" in str(e),e
        else:raise AssertionError("published outer spatial package after known private child/parent mutation")
    finally:
        stop.set();thread.join()
    assert acted.is_set() and not errors and not dest.exists()
    assert call("get_project")==before and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
    assert all(sha(p)==h for p,h in old.items())
    return True
def panel(path,backs,pictures,naive):
    im=Image.new("RGB",(1200,1065),"#121922");d=ImageDraw.Draw(im)
    def text(x,y,s,n=16,col="#d6e8ee"):d.text((x,y),s,font=ImageFont.load_default(size=n),fill=col)
    def disp(a):
        v=np.clip(a[:,:,:3],0.,1.);e=np.where(v<=.0031308,12.92*v,1.055*v**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(e*255))).resize((384,216),Image.Resampling.NEAREST)
    text(16,8,"KIMO / RENDERER-NATIVE CORRELATED 4x4 DEEP MICRO-RAY COVERAGE",15,"#82cec8")
    text(16,34,"Keep exact subpixel visibility when thin native geometry overlaps",23)
    for y,s in [(74,"Actual higher-resolution CC0 original backing independently averaged per 4x4 pixel"),(310,"Actual native joint correlated spatial coverage, colored holdouts and original backing"),(546,"Deliberately incorrect per-record pixel-average coverage and backing approximation"),(782,"Absolute actual correlated-minus-naive RGB error (display × 4)")]:
        text(16,y,s,16,"#e7cd96" if y>74 else "#cddde5")
    for i,(bg,good,bad) in enumerate(zip(backs,pictures,naive,strict=True)):
        for y,v in [(94,bg),(330,good),(566,bad),(802,np.abs(good[:,:,:3]-bad[:,:,:3])*4)]:im.paste(disp(v),(16+396*i,y))
    text(16,1038,"Native original spatial masks/depths and optical materials explicitly authored; Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0.",13,"#a8b9c5")
    im.save(path)
def run(call,stock,out):
    out.mkdir(parents=True,exist_ok=False)
    frames,sources,backs,mask=prep(stock,out)
    prior={p:sha(p) for p in [*backs,*[p for f in sources for p in f.values()]]}
    dest=out/"native-spatial";r=call(TOOL,**request(sources,backs,dest,W,H));metrics,pictures,naive,unaffected=check(r,dest,sources,backs,W,H)
    means=[exact_backing_mean(a) for a in frames]
    outside=[];changed=[];errors=[]
    for bg,good,bad,old_mask in zip(means,pictures,naive,mask,strict=True):
        delta=np.any(bg.view(np.uint32)!=good[:,:,:3].view(np.uint32),axis=2)
        assert not delta[old_mask].any() and delta.sum()>250
        diff=np.max(abs(good[:,:,:3]-bad[:,:,:3]),axis=2)
        assert np.count_nonzero(diff>.005)>100
        outside.append(int(old_mask.sum()));changed.append(int(delta.sum()));errors.append(int(np.count_nonzero(diff>.005)))
    assert metrics["max_wrong_mean_covariance_error"]>0. and metrics["max_wrong_mask_coverage_error"]>.05
    assert all(sha(p)==h for p,h in prior.items())
    metrics.update(stock_sha256=STOCK_SHA,license="Aerial Shot Of Sea With Speedboat / bellergy / CC0 1.0",source_frame_indices=list(INDICES),actual_highres_backing_dimensions=[W*4,H*4],
        exact_outside_averaged_original_pixels=outside,visibly_changed_pixels=changed,naive_error_over_005_pixels=errors,
        late_original_mask_refused=race(call,sources,backs,out,"mask"),late_original_highres_backing_refused=race(call,sources,backs,out,"backing"),competing_destination_preserved=race(call,sources,backs,out,"destination"),
        late_child_extra_member_refused=late_child_race(call,sources,backs,out,"child-extra"),
        late_child_provenance_same_stat_refused=late_child_race(call,sources,backs,out,"child-provenance"),
        late_top_level_extra_member_refused=late_child_race(call,sources,backs,out,"parent-extra"),
        late_child_symlink_refused=late_child_race(call,sources,backs,out,"child-symlink") if os.name=="posix" else None,
        native_camera_timeline_replay_words=replay(call,dest/"beauty",{"package":r["package"]["manifest"]["beauty"]},pictures,out,W,H),
        scope="actual higher-resolution CC0 stock as reviewed original per-spatial-lane backing and independently authored controlled native renderer 4x4 masks; no inferred original camera sample pattern, geometry, or scalar coverage approximation")
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));(out/"receipts.json").write_text(json.dumps(r,indent=2));panel(out/"native-deep-spatial-coverage-stock.png",means,pictures,naive);return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--mcp",type=Path,required=True);p.add_argument("--stock",type=Path,required=True);p.add_argument("--out",type=Path,required=True);a=p.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.stock.resolve(),a.out.resolve()),indent=2))

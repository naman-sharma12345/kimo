#!/usr/bin/env python3
"""OpenEXR SDK-authored original deep ID shot and independent f64 visible
associated RGBA oracle. Production does not use this SDK or oracle.
--generate fixture directory; --mcp native binary --out NEW_DIR.
"""
import argparse
from fractions import Fraction
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import sys
import numpy as np
import OpenEXR as exr
from deep_manifest_reference import group
ROOT=Path(__file__).resolve().parents[2]
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/object_sequence"
W,H=16,16
FIRST=1001;RECORD=7;RATE=dict(num=24000,den=1001);FPS=24000/1001
IDS=(0x80000001ffffffff,0x80000002ffffffff,0x70000001abcdef01,0x70000001abcdef02)
SINGLE_IDS=(0xf1111111,0xf2222222,0xf3333333,0xf4444444)
NAMES=("hero","foreground","wake","background")
MATERIAL=("red","glass","foam","water")
SELECTION=[dict(asset="hero",material="red"),dict(asset="wake",material="foam")]
COLOR=dict(colorInteropID="lin_rec709_scene",chromaticities=(.64,.33,.30,.60,.15,.06,.3127,.329),whiteLuminance=100.,kimoAlphaMode="associated")
TINY=float(np.float32(2**-100)); SUB=float(np.nextafter(np.float32(0),np.float32(1)))
MAX=float(np.finfo(np.float32).max)
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def raw_sha(a):return hashlib.sha256(np.asarray(a,dtype="<f4").tobytes()).hexdigest()
def sample(z,b,a,rgb,id=0):return (z,b,a,*rgb,id)
def manifest(single=False,lifetime=exr.LIFETIME_SHOT,changed=False,ambiguous=False):
    ids=SINGLE_IDS if single else IDS
    labels=list(zip(NAMES,MATERIAL))
    if changed:labels[3]=("background-renamed","water")
    if ambiguous:labels[1]=labels[0]
    entries=list(zip(ids,labels))
    m=exr.IDManifest()
    m.add(group(["objectid"] if single else ["objectid0","objectid1"],["asset","material"],"id" if single else "id2",entries,lifetime))
    return m

def fixture(i):
    # Unsorted original points with exact dyadic answers, finite overlapping
    # media and concurrent opaque limiting convention. ID0 and ID1 share low
    # 32 bits; chosen color must not accidentally include front nonselected ID.
    grid=[
     [sample(3,3,.5,(2.+i*.25,-.25,.5)),sample(1,1,.5,(.125,.75,.25),1)],
     [sample(1,1,1.,(.125,8.,.25),1),sample(2,2,1.,(4.,-.5,.25))],
     [sample(2,2,1.,(4.,-.5,.25)),sample(2,2,1.,(.5,2.,.125),1)],
     [sample(1,5,.75,(1.5,-.5,.375)),sample(3,3,.25,(.125,.25,.5),2),sample(2,6,.5,(.25,.5,.125),1)],
     [],
     [sample(1,1,0.,(.125,-.25,.5)),sample(2,2,.5,(.75,.25,.125),2),sample(3,3,1.,(.25,.5,4.),3)],
     [sample(1,1,TINY,(TINY*2,-TINY,TINY/2),2)],
     [sample(2,5,1.,(4.,.125,-.25)),sample(2,5,1.,(.125,2.,.25),1),sample(3,3,.25,(.125,.5,.25),2)],
    ]
    allgrid=[]
    for y in range(H):
        # Variation in selected visibility from frame/row, plus interior points
        for x in range(W):
            px=grid[x%8];p=list(px)
            if y%4==1 and x%8==0:p[1]=sample(1,1,[.25,.5,.75,1.][i],(.25,.125,.5),1)
            if y%4==2 and x%8==2:p.reverse()
            if y%4==3 and x%8==5:p[0]=sample(1,1,0.,(.25,.125,-.125))
            if i==3:p=[(*s[:-1],1 if s[-1]==0 else 3 if s[-1]==2 else s[-1]) for s in p]
            allgrid.append(p)
    return allgrid

def rounding_fixture():
    # Original native binary32 terms and dyadic extinction weights. The
    # exact rational answer is distinct from a rounded f64 midpoint.
    n=float(np.nextafter(np.float32(1),np.float32(2)))
    rows=[
        [sample(0,0,0.,(2**-24,-2**-24,2**-24)),sample(.5,.5,0.,(2**-60,-2**-60,0.)),sample(1,1,.5,(1.,-1.,1.))],
        [sample(0,0,0.,(-2**-24,2**-24,-2**-24)),sample(.5,.5,0.,(-2**-60,2**-60,0.)),sample(1,1,.5,(n,-n,n))],
        [sample(0,0,0.,(2**103,-2**103,0.)),sample(.5,.5,0.,(-2**60,2**60,0.)),sample(1,1,1.,(MAX,-MAX,0.))],
        [sample(0,0,.5,(0.,0.,0.),1),sample(1,1,0.,(SUB,-SUB,SUB)),sample(2,2,1.,(0.,0.,0.))],
        [sample(0,0,.5,(0.,0.,0.),1),sample(1,1,0.,(SUB,-SUB,SUB)),sample(2,2,.5,(0.,0.,0.),1),sample(3,3,0.,(SUB,-SUB,-SUB)),sample(4,4,1.,(0.,0.,0.))],
        [sample(0,0,0.,(MAX,-MAX,MAX)),sample(.5,.5,0.,(2**-60,-2**-60,0.)),sample(1,1,1.,(-MAX,MAX,-MAX))],
    ]
    return rows+[[] for _ in range(W*H-len(rows))]
def overflow_fixture():
    rows=[[sample(0,0,0.,(2**103,-2**103,0.)),sample(1,1,1.,(MAX,-MAX,0.))]]
    return rows+[[] for _ in range(W*H-1)]
def write(path,grid,w=W,h=H,i=0,single=False,man=None,extra=None):
    ids=SINGLE_IDS if single else IDS;names=["R","G","B","A","Z","ZBack"]+(["objectid"] if single else ["objectid0","objectid1"])
    arrays={n:np.empty((h,w),object) for n in names}
    for p,px in enumerate(grid):
        for n in names:
            if not px:arrays[n].flat[p]=None;continue
            if n in ("Z","ZBack","A","R","G","B"):
                pos=("Z","ZBack","A","R","G","B").index(n)
                # mixed f16 opacity/depth in one frame for independent native storage
                dtype=np.float16 if i==1 and n=="ZBack" else np.float32
                v=[s[pos] for s in px]
            else:
                dtype=np.uint32
                words=[ids[s[-1]] if s[-1]<len(ids) else s[-1] for s in px]
                v=[word if single else (word&0xffffffff if n=="objectid0" else word>>32) for word in words]
            arrays[n].flat[p]=np.array(v,dtype)
    h0=dict(COLOR,type=exr.deeptile if i%2 else exr.deepscanline,compression=exr.ZIPS_COMPRESSION if i%2 else exr.NO_COMPRESSION,
        kimoPlateFrame=FIRST+i,kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=Fraction(24000,1001),
        idManifest=manifest(single=single) if man is None else man)
    if i%2:
        t=exr.TileDescription();t.xSize,t.ySize=(5,3) if w<=16 else (64,32);t.mode=exr.ONE_LEVEL;t.roundingMode=exr.ROUND_DOWN;h0["tiles"]=t
    if extra:h0.update(extra)
    exr.File(h0,{n:exr.Channel(n,a,1,1,n not in "RGB") for n,a in arrays.items()}).write(str(path))
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    for i in range(4):
        src=folder/f"object_{FIRST+i}.exr";write(src,fixture(i),i=i)
        (folder/f"expected_{FIRST+i}.f32le").write_bytes(oracle(src)[0].astype("<f4").tobytes())
    write(folder/"single_uint32.exr",fixture(0),single=True)
    # SDK-authored valid wire with altered semantic mapping, frame lifetime,
    # unknown IDs and visible zero-alpha emission. Rust tests use these too.
    write(folder/"remap.exr",fixture(3),i=3,man=manifest(changed=True))
    write(folder/"frame_lifetime.exr",fixture(3),i=3,man=manifest(lifetime=exr.LIFETIME_FRAME))
    write(folder/"ambiguous.exr",fixture(3),i=3,man=manifest(ambiguous=True))
    g=fixture(3);g[-1]=[sample(1,1,1.,(.25,.5,.75),0x1234567890123456)]
    write(folder/"unknown.exr",g,i=3)
    g=fixture(3);g[-1]=[sample(1,1,0.,(2.,-1.,.5))]
    write(folder/"emission.exr",g,i=3)
    g=fixture(3);g[-1]=[sample(1,1,TINY,(MAX,-MAX,1.))]
    write(folder/"unassociate_overflow.exr",g,i=3)
    write(folder/"clock.exr",fixture(3),i=3,extra={"kimoPlateFrame":FIRST})
    write(folder/"rate.exr",fixture(3),i=3,extra={"framesPerSecond":Fraction(24,1)})
    write(folder/"wrong_color.exr",fixture(3),i=3,extra={"colorInteropID":"lin_ap1_scene"})
    write(folder/"straight.exr",fixture(3),i=3,extra={"kimoAlphaMode":"straight"})
    rd=folder/"rounding.exr";write(rd,rounding_fixture())
    (folder/"expected_rounding.f32le").write_bytes(rational_oracle(rd).astype("<f4").tobytes())
    write(folder/"overflow.exr",overflow_fixture())
def read_deep(path):
    with exr.File(str(path),separate_channels=True) as f:
        hdr=f.header();c={n:a.pixels.copy() for n,a in f.channels().items()}
        m=hdr["idManifest"];assert m.size()==1
        g=m[0];declared={e.id():dict(zip(g.getComponents(),e.text())) for e in g}
        ids={k for k,v in declared.items() if v in SELECTION}
    shape=c["A"].shape;records=[]
    for i,a in enumerate(c["A"].flat):
        px=[]
        if a is not None:
            for j in range(len(a)):
                v=[float(c[n].flat[i][j]) for n in ("Z","ZBack","A","R","G","B")]
                k=int(c["objectid"].flat[i][j]) if "objectid" in c else int(c["objectid0"].flat[i][j])+(int(c["objectid1"].flat[i][j])<<32)
                assert k in declared
                px.append((*v,k))
        records.append(px)
    return records,shape,ids

def optical_bin(rows,fs,ids):
    # Closed-form independent segment integral. All original extinction enters
    # tau; only selected original associated radiance/coverage source terms
    # are nonzero. Equal weights for simultaneous fully opaque records.
    if not rows:return np.zeros(4),1.
    opaque=[p for p in rows if p[2]==1.]
    if opaque:
        return np.array([math.fsum(p[k] for p in opaque if p[-1] in ids)/len(opaque) for k in (3,4,5,2)]),0.
    taus=[-math.log1p(-p[2]) for p in rows]
    tau=math.fsum(t*f for t,f in zip(taus,fs))
    gain=-math.expm1(-tau)/tau if tau else 1.
    contrib=[math.fsum(p[k]*f*(t/p[2] if p[2] else 1.) for p,f,t in zip(rows,fs,taus) if p[-1] in ids)*gain for k in (3,4,5,2)]
    return np.array(contrib),math.exp(-tau)
def optical_pixel(rows,ids):
    # Brute-force endpoint traversal: independent of production active-set
    # sweep or per-original visibility implementation.
    ends=sorted({d for p in rows for d in p[:2]});trans=1.;parts=[]
    for i,z in enumerate(ends):
        ps=[p for p in rows if p[0]==z and p[1]==z]
        color,t=optical_bin(ps,[1.]*len(ps),ids);parts.append(trans*color);trans*=t
        if i+1<len(ends):
            b=ends[i+1];ps=[p for p in rows if p[0]<p[1] and p[0]<=z and p[1]>=b]
            color,t=optical_bin(ps,[(b-z)/(p[1]-p[0]) for p in ps],ids);parts.append(trans*color);trans*=t
    return np.array([math.fsum(c[j] for c in parts) for j in range(4)],np.float32)
def oracle(path,all_ids=False):
    px,shape,ids=read_deep(path)
    if all_ids:ids={p[-1] for row in px for p in row}
    return np.array([optical_pixel(row,ids) for row in px],np.float32).reshape(*shape,4),sum(map(len,px))
def rational_float32(x):
    # Exact rational distance to the immediate IEEE binary32 neighbors,
    # ties-even. Dividing through binary64 is only a candidate nomination.
    if not x:return np.float32(0.)
    negative=x<0;x=abs(x)
    if x>=Fraction(MAX)+2**103:raise OverflowError("nearest FLOAT is infinite")
    with np.errstate(over="ignore"):
        bits=min(int(np.float32(float(x)).view(np.uint32)),0x7f7fffff)
    candidates=[]
    for b in range(max(0,bits-1),min(0x7f7fffff,bits+1)+1):
        v=np.uint32(b).view(np.float32);candidates.append((abs(Fraction(float(v))-x),b&1,b))
    b=min(candidates)[2]
    return np.uint32(b|(0x80000000 if negative else 0)).view(np.float32)
def rational_oracle(path):
    records,shape,ids=read_deep(path);values=[]
    for pixel in records:
        assert all(p[0]==p[1] for p in pixel) and len({p[0] for p in pixel})==len(pixel)
        trans=Fraction(1);acc=[Fraction(0)]*4
        for p in sorted(pixel,key=lambda p:p[0]):
            if p[-1] in ids:
                for i,k in enumerate((3,4,5,2)):acc[i]+=trans*Fraction(p[k])
            trans*=1-Fraction(p[2])
        values.append([rational_float32(v) for v in acc])
    return np.array(values,np.float32).reshape(*shape,4)
def read_rgba(path):
    with exr.File(str(path),separate_channels=True) as f:
        assert f.header()["kimoAlphaMode"]=="associated" and set(f.channels())==set("RGBA")
        assert all(c.type()==exr.FLOAT for c in f.channels().values())
        return np.stack([f.channels()[n].pixels for n in "RGBA"],axis=2)
def unassoc(x):
    out=x.copy();a=x[:,:,3:];np.divide(x[:,:,:3],a,out=out[:,:,:3],where=a!=0);assert np.isfinite(out).all()
    return out
def replay_words(x):
    u=unassoc(x);u[:,:,:3]*=u[:,:,3:];return u
def request(paths,out,w=W,h=H,single=False,selection=SELECTION):
    q=dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,
        association="scalar_associated_scene_linear",overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",
        id_channel="objectid" if single else "objectid0",selection=selection,
        frames=[dict(frame=FIRST+i,source_path=str(p),bytes=p.stat().st_size,sha256=sha(p)) for i,p in enumerate(paths)])
    if not single:q["id_high_channel"]="objectid1"
    return q
def compare_package(receipt,dest,paths,expected,single=False,selection=SELECTION,selected_indices=(0,2)):
    manifest=json.loads((dest/"manifest.json").read_text());proof=json.loads((dest/"provenance.json").read_text())
    assert sha(dest/"manifest.json")==receipt["package"]["manifest_sha256"]
    assert sha(dest/"provenance.json")==receipt["package"]["provenance_sha256"]
    assert manifest["alpha"]=="associated" and manifest["storage"]=="float32" and manifest["rate"]==RATE
    assert proof["source_sample_bits_untouched"] and proof["reviewed_snapshot_and_final_original_sha256"]
    expected_ids=SINGLE_IDS if single else IDS
    assert proof["selected"]==[dict(id=f"0x{expected_ids[j]:0{8 if single else 16}x}",components=selection[i]) for i,j in enumerate(selected_indices)]
    actual=[];absmax=0.;exact=0;words=0;max_code_distance=0
    for i,(row,want,p) in enumerate(zip(manifest["frames"],expected,paths)):
        f=dest/row["file"];actual_rgba=read_rgba(f);assert sha(f)==row["sha256"] and row["bytes"]==f.stat().st_size
        # Direct SDK associated FLOAT words against independent true optical
        # oracle. No broad absolute tolerance that hides tiny HDR details:
        # one storage step only for non-dyadic f64 implementation variants.
        diff=np.abs(actual_rgba.astype(np.float64)-want.astype(np.float64))
        # Compare actual adjacent binary32 codes, not spacing() at MAX or
        # powers of two (where spacing may be infinite or asymmetric).
        aa=actual_rgba.view(np.uint32);ww=want.view(np.uint32)
        distances=np.abs(aa.astype(np.int64)-ww.astype(np.int64))
        distances=np.where(actual_rgba==want,0,distances) # numeric signed zero
        assert np.all(distances<=1),(i,int(distances.max()),np.unravel_index(np.argmax(distances),diff.shape))
        max_code_distance=max(max_code_distance,int(distances.max()))
        exact+=int(np.count_nonzero(aa==ww));words+=want.size
        absmax=max(absmax,float(diff.max()));actual.append(actual_rgba)
        report=proof["frames"][i];assert report["source"]["sha256"]==sha(p)
        assert report["native_associated_rgba_f32le_sha256"]==raw_sha(actual_rgba)
        assert report["decoded_straight_rgba_f32le_sha256"]==raw_sha(unassoc(actual_rgba))
        assert receipt["package"]["frames"][i]["straight_rgba_f32le_sha256"]==raw_sha(unassoc(actual_rgba))
    return actual,dict(associated_words=words,associated_exact_words=exact,max_associated_absolute_error=absmax,max_associated_adjacent_float_code_distance=max_code_distance)
def replay(call,dest,receipt,actual,out,w,h):
    call("new_project",width=w,height=h,fps=FPS,render_quality="current")
    call("set_color_pipeline",settings=dict(enabled=True,working_gamut=0,input_gamut=0,input_transfer=0,tone_map=False,gamut_compress=False))
    track=call("add_track")["track_id"];before=call("get_project");hist=call("history_list")
    q=dict(directory=str(dest),manifest_sha256=receipt["package"]["manifest_sha256"],track_id=track,record_start_frame=RECORD)
    plan=call("ingest_verified_exr_sequence",**q,dry_run=True);assert call("get_project")==before and call("history_list")==hist
    r=call("ingest_verified_exr_sequence",**q);assert r["frames"]==plan["frames"]
    for i,row in enumerate(r["frames"]):
        assert row["decoded_straight_rgba_f32le_sha256"]==raw_sha(unassoc(actual[i]))
        assert row["source_frame"]==FIRST+i and row["record_frame"]==RECORD+i
    after=call("get_project");call("undo");assert call("get_project")==before
    call("redo");assert call("get_project")==after
    saved=out/"visible-object.kimo";call("save_project",path=str(saved))
    def check(label):
        call("export_scene_linear_exr_sequence",dest_dir=str(out/label),start_frame=RECORD,frame_count=len(actual),alpha_mode="associated")
        for i,x in enumerate(actual):
            want=replay_words(x);got=read_rgba(out/label/f"frame_{RECORD+i:08}.exr")
            assert np.array_equal(got.view(np.uint32),want.view(np.uint32)),(label,i,float(np.max(abs(got-want))))
    check("timeline-native");call("load_project",path=str(saved));check("timeline-reloaded")
    return sum(x.size for x in actual)*2
def run(call,out,fixtures=FIX):
    out.mkdir(parents=True,exist_ok=False)
    ds=out/"sdk-input";shutil.copytree(fixtures,ds)
    sources=[ds/f"object_{FIRST+i}.exr" for i in range(4)];original={p:sha(p) for p in ds.iterdir()}
    want=[oracle(p)[0] for p in sources]
    assert np.array_equal(want[0][0,:3],np.array([[1.,-.125,.25,.25],[0.,0.,0.,0.],[2.,-.25,.125,.5]],np.float32))
    assert np.count_nonzero(want[3])==0 and np.array_equal(want[0][0,6],np.array([2*TINY,-TINY,TINY/2,TINY],np.float32))
    target=out/"visible-shot";receipt=call("render_verified_deep_object_sequence",**request(sources,target))
    actual,stats=compare_package(receipt,target,sources,want)
    words=replay(call,target,receipt,actual,out,W,H)
    single=ds/"single_uint32.exr";sg=out/"single-id";sr=call("render_verified_deep_object_sequence",**request([single],sg,single=True))
    _,sstats=compare_package(sr,sg,[single],[oracle(single)[0]],True)
    rounding=ds/"rounding.exr";rr=out/"exact-rounding";expect_round=rational_oracle(rounding)
    rs=call("render_verified_deep_object_sequence",**request([rounding],rr))
    rd,rstats=compare_package(rs,rr,[rounding],[expect_round])
    assert np.array_equal(rd[0].view(np.uint32),expect_round.view(np.uint32))
    assert list(rd[0][0,0].view(np.uint32))==[0x3f800001,0xbf800001,0x3f800000,0x3f000000]
    assert list(rd[0][0,1].view(np.uint32))==[0x3f800000,0xbf800000,0x3f800000,0x3f000000]
    assert list(rd[0][0,2].view(np.uint32))==[0x7f7fffff,0xff7fffff,0,0x3f800000]
    neg=[];before=call("get_project");hist=call("history_list")
    def refuse(label,q,contains=None,prior=None):
        try:call("render_verified_deep_object_sequence",**q)
        except RuntimeError as e:
            if contains:assert contains in str(e),(label,str(e))
            neg.append((label,str(e)))
        else:raise AssertionError(f"unexpected acceptance: {label}")
        if prior is None:assert not Path(q["output_dir"]).exists()
        else:assert sha(Path(q["output_dir"])/"manifest.json")==prior
        assert call("get_project")==before and call("history_list")==hist
    for lab,needle in [("remap","mapping"),("frame_lifetime","lifetime"),("ambiguous","ambiguous"),("unknown","undeclared"),("emission","zero-alpha emission"),("unassociate_overflow","unassociation overflow"),("clock","clock marker"),("rate","frame rate"),("wrong_color","Color Interop ID"),("straight","alpha marker")]:
        refuse(lab,request(sources[:3]+[ds/f"{lab}.exr"],out/f"bad-{lab}"),needle)
    for lab,edit,needle in [
        ("gap",lambda q:q["frames"][-1].update(frame=1005),"contiguous"),
        ("wrong-size",lambda q:q["frames"][-1].update(bytes=8),"aggregate reviewed deep source"),
        ("wrong-hash",lambda q:q["frames"][-1].update(sha256="0"*64),"SHA256"),
        ("wrong-rate",lambda q:q.update(rate={"num":48000,"den":2002}),"canonical exact rational"),
        ("reversed-id",lambda q:q.update(id_channel="objectid1",id_high_channel="objectid0"),"canonical"),
        ("partial-name",lambda q:q.update(selection=[{"asset":"hero"}]),"every exact component")]:
        q=request(sources,out/f"bad-{lab}");edit(q);refuse(lab,q,needle)
    try:rational_oracle(ds/"overflow.exr")
    except OverflowError:pass
    else:raise AssertionError("invalid rational overflow adversary")
    refuse("float-overflow-midpoint",request([ds/"overflow.exr"],out/"bad-overflow-midpoint"),"finite FLOAT storage")
    truncated=out/"truncated.exr";truncated.write_bytes(sources[-1].read_bytes()[:-17])
    refuse("truncated",request(sources[:3]+[truncated],out/"bad-truncated"))
    p=out/"same-stat.exr";shutil.copyfile(sources[-1],p);q=request(sources[:3]+[p],out/"bad-same-stat")
    b=p.read_bytes();t=p.stat();m=bytearray(b);m[-1]^=1;p.write_bytes(m);os.utime(p,ns=(t.st_atime_ns,t.st_mtime_ns))
    assert p.stat().st_size==t.st_size and p.stat().st_mtime_ns==t.st_mtime_ns
    refuse("same-stat-source-decoy",q,"SHA256")
    if os.name!="nt":
        link=out/"linked.exr";link.symlink_to(sources[-1]);refuse("symlink",request(sources[:3]+[link],out/"bad-link"),"nonsymlink")
    prior=sha(target/"manifest.json");refuse("prior-package",request(sources,target),prior=prior)
    assert all(sha(p)==v for p,v in original.items())
    assert not any(p.name.startswith(".kimo-verified-sequence-") for p in out.iterdir())
    evidence=dict(sdk=exr.__version__,frames=4,rational_rate="24000/1001",**stats,single_uint32=sstats,exact_rational_rounding=rstats,exact_native_replay_words=words,negative_transactions=neg,
        tiny_alpha_signed_hdr_exact=True,same_low_distinct_high=True,absent_selected_frame_exact_zero=True,originals_unchanged=True,project_undo_redo_and_reload=True)
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));(out/"native-receipts.json").write_text(json.dumps(receipt,indent=2))
    return evidence
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=120) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

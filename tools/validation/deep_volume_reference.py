#!/usr/bin/env python3
"""Actual native unculled deep volume generation from independently authored
camera-space fields. Brute-force Cartesian cell/slab oracle uses exact
Fractions (not incremental traversal); Decimal(200) physical emission and
extinction, SDK every-channel/count audit, and an independent native joint
encoded-volume + separately authored deep geometry/holdout finish."""
import argparse,copy,hashlib,json,math,os,struct,sys
from contextlib import contextmanager
from decimal import Decimal as D,localcontext
from fractions import Fraction as F
from functools import lru_cache
from itertools import product
from pathlib import Path
from tempfile import TemporaryDirectory
import numpy as np
import OpenEXR as exr
from chromatic_finish_reference import COLOR,PROFILE,read_beauty,write_background
from chromatic_deep_shutter_reference import optical,rounded,LEDGERS
from deep_object_sequence_reference import ROOT,FIRST,RATE,sha,replay
from deep_delivery_reference import raw_attrs
TOOL="render_verified_chromatic_deep_volume_sequence"
JOIN="render_verified_chromatic_deep_contribution_sequence"
MODEL="reviewed_camera_space_piecewise_constant_extinction_emission_per_metre_v1"
CAMERA="centred_dyadic_pinhole_camera_z_metres_v1"
NAMES=("A","AB","AG","AR","B","G","R","Z","ZBack")
OPT=("Z","ZBack","AR","AG","AB","A","R","G","B")
SDK_DEEP_STATE=dict(original_header="exact standard deepImageState/deepImageState/03 (TIDY), legacy SDK recognizes original file and complete header; Python binding does not expose enum value",
    sdk_count_channel_decode="temporary scanline compatibility view omits only deepImageState; absolute chunk offsets rebased; all packed sample bytes and all other header fields byte-identical",
    original_native_receipt_and_reopened_raw_checked=True,original_unchanged=True)
W,H=7,5
GRID=dict(dimensions=[4,3,5],origin_ticks=[-7,-5,8],cell_ticks=[4,4,3],position_shift=2)
LAYERS=("Core","Flare","Veil")
def cfg(w=W,h=H,g=GRID,slope=3):
    return dict(width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,
                field_model=MODEL,camera_model=CAMERA,camera_slope_shift=slope,grid=copy.deepcopy(g))
def descriptor(c):
    g=c["grid"]
    return b"KDVOL001/camera-grid-config\0"+struct.pack("<7I3i4If",c["width"],c["height"],c["camera_slope_shift"],g["position_shift"],*g["dimensions"],*g["origin_ticks"],*g["cell_ticks"],c["gamut"],c["reference_white_nits"])
def field_bytes(c,frame,field):
    g=c["grid"];field=np.asarray(field,dtype="<f4")
    assert field.shape==(g["dimensions"][2],g["dimensions"][1],g["dimensions"][0],7)
    header=b"KDVOL001"+struct.pack("<3I3i",*g["dimensions"],frame,c["rate"]["num"],c["rate"]["den"])+hashlib.sha256(descriptor(c)).digest()
    assert len(header)==64
    return header+field.tobytes()
def source(path):
    return dict(source_path=str(path),bytes=path.stat().st_size,sha256=sha(path))
def field_author(path,c,frame,field):
    path.write_bytes(field_bytes(c,frame,field))
    return dict(frame=frame,**source(path))
def field_read(path,c,frame):
    # Independently decode the entire actual pinned field consumed.
    raw=path.read_bytes();dim=c["grid"]["dimensions"]
    assert raw[:8]==b"KDVOL001" and struct.unpack("<3I3i",raw[8:32])==(*dim,frame,c["rate"]["num"],c["rate"]["den"])
    assert raw[32:64]==hashlib.sha256(descriptor(c)).digest()
    assert len(raw)==64+28*math.prod(dim)
    return np.frombuffer(raw[64:],"<f4").reshape(dim[2],dim[1],dim[0],7).copy()
def request(c,paths,dest,compression="zips"):
    return dict(c,output_dir=str(dest),compression=compression,frames=[dict(frame=FIRST+i,**source(p)) for i,p in enumerate(paths)])
def test_field(c,i=0):
    nx,ny,nz=c["grid"]["dimensions"]
    a=np.zeros((nz,ny,nx,7),np.float32)
    for z,y,x in product(range(nz),range(ny),range(nx)):
        k=(3*x+2*y+z+i)%7
        if k==0:continue
        if k==1:a[z,y,x]=[0,.0,.25,.5,2.,-.25,1.25]
        elif k==2:a[z,y,x]=[.125,.5,0.,.125,-.5,.125,2.]
        elif k==3:a[z,y,x]=[.5,.25,.75,.375,.125,.5,.25]
        elif k==4:a[z,y,x]=[2.**-19,2.**-30,0.,2.**-18,2.**15,-2.**10,.125]
        elif k==5:a[z,y,x]=[.25,.25,.5,.75,.125,.25,1.5]
        else:a[z,y,x]=[.125,.125,.125,.125,0.,0.,0.]
    return a
def dec(x):
    if isinstance(x,F):return D(x.numerator)/D(x.denominator)
    return D(float(x))
def candidates(c,x,y):
    # Independent per-cell ray-box intersection. Form every intersecting
    # Cartesian cell candidate from individual slab tests; no native DDA,
    # incremental next event, or dependence on sorted sample counts.
    g=c["grid"];scale=1<<g["position_shift"];s=1<<c["camera_slope_shift"]
    ray=(F(2*x+1-c["width"],s),F(c["height"]-2*y-1,s),F(1))
    ranges=[]
    near=F(g["origin_ticks"][2],scale);far=F(g["origin_ticks"][2]+g["cell_ticks"][2]*g["dimensions"][2],scale)
    for k,r in enumerate(ray):
        possible=[]
        for idx in range(g["dimensions"][k]):
            lo=F(g["origin_ticks"][k]+idx*g["cell_ticks"][k],scale);hi=lo+F(g["cell_ticks"][k],scale)
            if not r:
                if lo<=0<hi:possible.append((idx,near,far))
            else:
                a,b=sorted((lo/r,hi/r))
                if max(a,near)<min(b,far):possible.append((idx,max(a,near),min(b,far)))
        ranges.append(possible)
    hits=[]
    for a,b,c0 in product(*ranges):
        lo=max(a[1],b[1],c0[1]);hi=min(a[2],b[2],c0[2])
        if lo<hi:hits.append((lo,hi,(c0[0],b[0],a[0])))
    hits.sort()
    assert all(a[1]<=b[0] for a,b in zip(hits,hits[1:]))
    norm2=sum(r*r for r in ray)
    return hits,norm2
@lru_cache(maxsize=120000)
def physical_words(lo,hi,norm2,coeff):
    with localcontext() as ctx:
        ctx.prec=200;length=dec(hi-lo)*dec(norm2).sqrt()
        sig=[dec(v) for v in coeff[:4]];j=[dec(v) for v in coeff[4:]]
        op=[D(1)-(-a*length).exp() if a else D(0) for a in sig]
        rad=[j[k]*length if not sig[k+1] else j[k]*op[k+1]/sig[k+1] for k in range(3)]
        true=(*op,*rad,dec(lo),dec(hi))
        native=(rounded(op[0]),rounded(op[3]),rounded(op[2]),rounded(op[1]),rounded(rad[2]),rounded(rad[1]),rounded(rad[0]),rounded(lo),rounded(hi))
        return native,true
def expected_field(c,field):
    records=[];continuous=[];count=0;empty=0;visited=0
    errs=dict(max_depth_abs=0.,max_opacity_abs=0.,max_radiance_abs=0.,max_encoded_relative_span_error=0.)
    for y in range(c["height"]):
        for x in range(c["width"]):
            hits,norm2=candidates(c,x,y);visited+=len(hits);r=[];cr=[]
            for lo,hi,idx in hits:
                coeff=tuple(map(float,field[idx]))
                if not any(coeff):continue
                words,true=physical_words(lo,hi,norm2,coeff)
                assert words[7]<words[8] and all(np.isfinite(words))
                stored_span=F(float(words[8]))-F(float(words[7]));geometric_span=hi-lo
                relative=abs(stored_span-geometric_span)/geometric_span
                assert relative<=F(1,100),(lo,hi,stored_span,relative)
                errs["max_encoded_relative_span_error"]=max(errs["max_encoded_relative_span_error"],float(relative))
                r.append(words);cr.append((lo,hi,norm2,coeff))
                for native,physical,key in zip(words,[true[k] for k in (0,3,2,1,6,5,4,7,8)],["max_opacity_abs"]*4+["max_radiance_abs"]*3+["max_depth_abs"]*2):
                    with localcontext() as cx:
                        cx.prec=200;errs[key]=max(errs[key],float(abs(D(float(native))-physical)))
            count+=len(r);empty+=int(not r);records.append(r);continuous.append(cr)
    return records,continuous,dict(native_records=count,empty_rays=empty,visited_intervals=visited,**errs)
@contextmanager
def sdk_sample_file(path):
    # OpenEXR Python 3.5.5 modern File rejects the valid registered
    # DeepImageState enum. Its legacy original header can open the complete
    # physical file but exposes the enum as None; audit exact original raw
    # name/type/code independently. The temporary SDK sample-decoding view
    # changes no channel, count, compression or packed chunk byte.
    attrs=raw_attrs(path)
    if b"deepImageState" not in attrs:
        with exr.File(str(path),separate_channels=True) as f:yield f
        return
    assert attrs[b"deepImageState"]==(b"deepImageState",b"\x03")
    assert attrs[b"type"]==(b"string",b"deepscanline")
    raw=path.read_bytes();original_sha=hashlib.sha256(raw).hexdigest()
    assert exr.isOpenExrFile(str(path))
    legacy=exr.InputFile(str(path))
    try:assert legacy.isComplete() and "deepImageState" in legacy.header()
    finally:legacy.close()
    pos=8;span=None
    while raw[pos]!=0:
        start=pos;k=raw[pos:raw.index(b"\0",pos)]
        pos+=len(k)+1;pos=raw.index(b"\0",pos)+1
        length=struct.unpack_from("<I",raw,pos)[0];pos+=4+length
        if k==b"deepImageState":
            assert span is None
            span=(start,pos)
    assert span is not None
    a,b=span;delta=b-a;end=pos+1
    chunk_count=struct.unpack("<i",attrs[b"chunkCount"][1])[0]
    assert chunk_count>0
    table_end=end+8*chunk_count
    old=struct.unpack_from("<"+"Q"*chunk_count,raw,end)
    assert all(table_end<=x<len(raw) for x in old)
    rebased=struct.pack("<"+"Q"*chunk_count,*[x-delta for x in old])
    view=raw[:a]+raw[b:end]+rebased+raw[table_end:]
    assert view[table_end-delta:]==raw[table_end:]
    assert tuple(x+delta for x in struct.unpack_from("<"+"Q"*chunk_count,view,end-delta))==old
    with TemporaryDirectory(prefix="kimo-deep-sdk-view-") as tmp:
        dst=Path(tmp)/"decode.exr";dst.write_bytes(view)
        assert raw_attrs(dst)=={k:v for k,v in attrs.items() if k!=b"deepImageState"}
        try:
            with exr.File(str(dst),separate_channels=True) as f:yield f
        finally:assert sha(path)==original_sha
def read_native(path,layer="Core",expected=None):
    result=[];counts=hashlib.sha256();planes={n:hashlib.sha256() for n in NAMES};samples=0
    with sdk_sample_file(path) as f:
        h=f.header();ch=f.channels()
        assert h["type"] in (exr.deepscanline,exr.deeptile) and h["kimoDeepChromatic"]==PROFILE
        names=set(ch);assert names==set(NAMES) or (layer=="Veil" and names==set(NAMES)-set("RGB"))
        # The Python binding infers Channel.type from the first decoded
        # sample; an entirely empty plane reports NUM_PIXELTYPES even
        # when its actual header is FLOAT. Verify complete chlist bytes
        # independently and allow that SDK sentinel only for all-empty
        # planes. All actual nonempty samples must still be FLOAT32.
        actual_channels=raw_attrs(path)[b"channels"]
        expected_channels=b"".join(n.encode()+b"\0"+struct.pack("<iB3xii",2,int(n not in "RGB"),1,1)
            for n in sorted(names))+b"\0"
        assert actual_channels==(b"chlist",expected_channels)
        for n,v in ch.items():
            assert v.xSampling==v.ySampling==1 and v.pLinear==(n not in "RGB")
            assert v.pixels.shape==ch["A"].pixels.shape
            if v.type()!=exr.FLOAT:
                assert v.type()==exr.PixelType.NUM_PIXELTYPES and all(a is None or len(a)==0 for a in v.pixels.flat)
        if expected is not None:
            assert h["type"]==exr.deepscanline and h["kimoAlphaMode"]=="component_associated"
            assert raw_attrs(path)[b"deepImageState"]==(b"deepImageState",bytes([3]))
            for i,n in enumerate(("kimoPlateFrame","kimoPlateRateNum","kimoPlateRateDen")):assert h[n]==expected[i]
            assert h["framesPerSecond"]==F(expected[1],expected[2])
        for j,v in enumerate(ch["A"].pixels.flat):
            n=0 if v is None else len(v);counts.update(struct.pack("<I",n));samples+=n
            rows=[];q=[]
            if n:
                values={k:v.pixels.flat[j] for k,v in ch.items()}
                assert all(len(v)==n for v in values.values())
                for k,v in values.items():planes[k].update(v.astype("<f4").tobytes())
                for k in range(n):
                    native=tuple(float(values[name][k]) if name in values else 0. for name in NAMES)
                    if expected is not None:assert native[7]<native[8]
                    q.append(native)
                    rows.append((layer,*(float(values[name][k]) if name in values else 0. for name in OPT)))
            else:assert all(a is None or len(a)==0 for a in (v.pixels.flat[j] for v in ch.values()))
            if expected is not None:assert all(a[8]<=b[7] for a,b in zip(q,q[1:]))
            result.append((q,rows))
    return result,dict(samples=samples,sample_count_u32le_sha256=counts.hexdigest(),
        native_planes_sha256={n:h.hexdigest() for n,h in planes.items() if n in names})
def check_receipts(ret,dest):
    m=json.loads((dest/"manifest.json").read_text());p=json.loads((dest/"provenance.json").read_text())
    assert m==ret["package"]["manifest"] and p==ret["proof"]
    for n in ("manifest","provenance"):assert sha(dest/(n+".json"))==ret["package"][n+"_sha256"]
    for fr in m["frames"]:
        path=dest/fr["file"];assert path.stat().st_size==fr["bytes"] and sha(path)==fr["sha256"]
    return m,p
def check_volume(ret,dest,c,paths):
    m,p=check_receipts(ret,dest)
    assert m["camera_grid_config_sha256"]==hashlib.sha256(descriptor(c)).hexdigest()
    assert p["camera_grid_config_sha256"]==m["camera_grid_config_sha256"] and p["unculled"]
    stats=dict(frames=len(paths),native_records=0,visited_intervals=0,empty_rays=0,native_raw_words=0,exact_native_raw_words=0,
        max_depth_abs=0.,max_opacity_abs=0.,max_radiance_abs=0.,max_encoded_relative_span_error=0.,max_native_raw_ulp=0)
    results=[];continuous=[]
    for i,(path,fr,pf) in enumerate(zip(paths,m["frames"],p["frames"],strict=True)):
        frame=FIRST+i;f=field_read(path,c,frame)
        want,cr,oracle=expected_field(c,f)
        got,raw=read_native(dest/fr["file"],expected=(frame,c["rate"]["num"],c["rate"]["den"]))
        assert raw==pf["generated_native_raw"]==pf["reopened_native_raw"]
        assert pf["source"]==dict(frame=frame,**source(path))
        for n in ("native_records","visited_intervals","empty_rays"):
            assert pf["stats"][n]==oracle[n],(n,pf["stats"],oracle)
            stats[n]+=oracle[n]
        for n in ("max_depth_abs","max_opacity_abs","max_radiance_abs","max_encoded_relative_span_error"):stats[n]=max(stats[n],oracle[n])
        assert abs(pf["stats"]["max_encoded_interval_relative_span_error"]-oracle["max_encoded_relative_span_error"])<=2e-18
        for (g,_),w in zip(got,want,strict=True):
            assert len(g)==len(w),(i,g,w)
            if not w:continue
            g=np.asarray(g,np.float32);w=np.asarray(w,np.float32)
            diff=np.abs(g.view(np.int32).astype(np.int64)-w.view(np.int32).astype(np.int64));diff[g==w]=0
            assert np.array_equal(g[:,7:].view(np.uint32),w[:,7:].view(np.uint32)),(i,g,w)
            # Algebraic exact native boundaries; optical libm f64 round
            # against 200-digit real formula, permit only 1 adjacent code.
            assert diff.max()<=1,(i,g,w,diff)
            stats["max_native_raw_ulp"]=max(stats["max_native_raw_ulp"],int(diff.max()))
            stats["native_raw_words"]+=g.size;stats["exact_native_raw_words"]+=int(np.count_nonzero(g.view(np.uint32)==w.view(np.uint32)))
        results.append([r for _,r in got]);continuous.append(cr)
    return stats,results,continuous
def tag(i):
    return dict(kimoPlateFrame=FIRST+i,kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=F(RATE["num"],RATE["den"]))
def hero_author(path,rows,layer,c,i):
    # Independent standard SDK point/interval sources, not generated
    # from volume output. No private IDs or hidden alpha substitutions.
    w,h=c["width"],c["height"];names=NAMES if layer!="Veil" else tuple(n for n in NAMES if n not in "RGB")
    arr={n:np.empty((h,w),object) for n in names}
    for k,r in enumerate(rows):
        for n in names:
            arr[n].flat[k]=np.array([v[OPT.index(n)] for v in r],np.float32) if r else None
    tiled=bool(i%2)
    hd=dict(COLOR, type=exr.deeptile if tiled else exr.deepscanline,compression=exr.ZIPS_COMPRESSION,
            kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated",**tag(i))
    if tiled:
        t=exr.TileDescription();t.xSize=min(w,32);t.ySize=min(h,16);t.mode=exr.ONE_LEVEL;hd["tiles"]=t
    exr.File(hd,{n:exr.Channel(n,v,1,1,n not in "RGB") for n,v in arr.items()}).write(str(path))
def joint_request(c,src,backs,dest):
    return dict(output_dir=str(dest),width=c["width"],height=c["height"],first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,
        association="component_associated_scene_linear",overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",
        plates=[dict(name=n,role="holdout" if n=="Veil" else "beauty") for n in reversed(LAYERS)],
        frames=[dict(frame=FIRST+i,sources=[dict(plate=n,**source(row[n])) for n in reversed(LAYERS)],opaque_background=dict(path=str(b),bytes=b.stat().st_size,sha256=sha(b))) for i,(row,b) in enumerate(zip(src,backs,strict=True))])
def continuous_picture(cr,hero,bg):
    # Independent true field coefficient integration: split into all union
    # endpoints of continuous rational voxel intervals and independently
    # authored decoded point/interval original hero records. Unlike encoded
    # EXR reference, no quantized volume alpha or depth is used here.
    if not cr and not hero:return tuple(map(float,bg))
    with localcontext() as ctx:
        ctx.prec=200
        endpoints=set()
        native=[]
        for r in hero:
            z,b=F(r[1]),F(r[2]);endpoints.update((z,b));native.append((z,b,r))
        for z,b,_,_ in cr:endpoints.update((z,b))
        ends=sorted(endpoints);out=[]
        for k in range(3):
            L=D(0);T=D(1)
            for i,z in enumerate(ends):
                pts=[r for a,b,r in native if a==b==z]
                opaque=[r for r in pts if r[3+k]==1.]
                if opaque:
                    L+=T*sum(dec(r[7+k]) for r in opaque)/D(len(opaque));T=D(0);break
                terms=[]
                for r in pts:
                    a=dec(r[3+k]);tau=-(1-a).ln() if a else D(0)
                    terms.append((tau,dec(r[7+k])*tau/a if a else dec(r[7+k])))
                def apply(ts,L,T):
                    tau=sum((x[0] for x in ts),D(0));j=sum((x[1] for x in ts),D(0))
                    tr=(-tau).exp() if tau else D(1);s=(1-tr)/tau if tau else D(1)
                    return L+T*j*s,T*tr
                L,T=apply(terms,L,T)
                if i+1==len(ends):continue
                b=ends[i+1];ts=[]
                for a,z1,norm2,coef in cr:
                    if a<=z and b<=z1:
                        length=dec(b-z)*dec(norm2).sqrt()
                        ts.append((dec(coef[k+1])*length,dec(coef[k+4])*length))
                for a,z1,r in native:
                    if a<z1 and a<=z and b<=z1:
                        alpha=dec(r[3+k]);assert alpha<1
                        tau=-(1-alpha).ln() if alpha else D(0);fraction=dec((b-z)/(z1-a))
                        ts.append((tau*fraction,dec(r[7+k])*(tau/alpha if alpha else 1)*fraction))
                L,T=apply(ts,L,T)
            out.append(float(L+T*dec(bg[k])))
        return tuple(out)
def check_joint(ret,dest,c,src,backs,continuous):
    m,p=check_receipts(ret,dest);pics=[];outside=[];clear=[]
    metrics=dict(utility_words=0,utility_exact=0,beauty_words=0,beauty_exact=0,max_ulp=0,max_continuous_abs=0.,
        max_continuous_rel=0.,outside_pixels=0,changed_pixels=0,partial_depth_hero_pixels=0)
    for i,(row,b,fr,pf) in enumerate(zip(src,backs,m["frames"],p["frames"],strict=True)):
        originals=[]
        for n,report in zip(LAYERS,pf["sources"],strict=True):
            rr,raw=read_native(row[n],n);originals.append([r for _,r in rr])
            assert report["consumed_original_raw"]==raw,(n,report["consumed_original_raw"],raw)
        with exr.File(str(b),separate_channels=True) as f:
            bg=np.stack([f.channels()[n].pixels.copy() for n in "RGB"],-1)
        reference=[];wantpic=[];phys=[];mask=[]
        with localcontext() as ctx:
            ctx.prec=200
            for j,(vol,hero,veil) in enumerate(zip(*originals,strict=True)):
                bg0=bg.reshape(-1,3)[j];L,T,led=optical(tuple(vol+hero+veil));d={**dict(zip(LEDGERS,map(rounded,led))),
                    **{"ray.T"+n:rounded(T[k]) for k,n in enumerate("RGBA")},
                    **{"joint."+n:rounded(L[k]) for k,n in enumerate("RGB")}}
                reference.append(d)
                if not vol and not hero and not veil:wantpic.append((*bg0,1.))
                else:wantpic.append((*[rounded(L[k]+T[k]*dec(bg0[k])) for k in range(3)],1.))
                phys.append(continuous_picture(continuous[i][j],hero+veil,bg0))
                mask.append(not vol and not hero and not veil)
                metrics["partial_depth_hero_pixels"]+=int(any(v[1]<h[1]<v[2] for v in vol for h in hero))
        with exr.File(str(dest/fr["file"]),separate_channels=True) as f:
            channels=f.channels();assert set(channels)==set(reference[0])
            utility={n:v.pixels.copy() for n,v in channels.items()}
        for n,actual in utility.items():
            want=np.array([v[n] for v in reference],np.float32).reshape(actual.shape)
            diff=np.abs(actual.view(np.int32).astype(np.int64)-want.view(np.int32).astype(np.int64));diff[actual==want]=0
            assert diff.max()<=1,(n,diff.max())
            metrics["utility_words"]+=actual.size;metrics["utility_exact"]+=int(np.count_nonzero(actual.view(np.uint32)==want.view(np.uint32)))
            metrics["max_ulp"]=max(metrics["max_ulp"],int(diff.max()))
        pic=read_beauty(dest/"beauty"/fr["file"]);want=np.asarray(wantpic,np.float32).reshape(pic.shape)
        diff=np.abs(pic.view(np.int32).astype(np.int64)-want.view(np.int32).astype(np.int64));diff[pic==want]=0
        assert diff.max()<=1,(diff.max(),i)
        metrics["beauty_words"]+=pic.size;metrics["beauty_exact"]+=int(np.count_nonzero(pic.view(np.uint32)==want.view(np.uint32)))
        metrics["max_ulp"]=max(metrics["max_ulp"],int(diff.max()))
        ph=np.asarray(phys).reshape(bg.shape);delta=np.abs(pic[:,:,:3].astype(np.float64)-ph)
        metrics["max_continuous_abs"]=max(metrics["max_continuous_abs"],float(delta.max()))
        metrics["max_continuous_rel"]=max(metrics["max_continuous_rel"],float((delta/np.maximum(1.,np.abs(ph))).max()))
        # Continuous vs native optical quantization measured. Encoded
        # reference above remains the hard native all-word gate.
        assert (delta/np.maximum(1.,np.abs(ph))).max()<2e-5
        mask=np.asarray(mask,bool).reshape(bg.shape[:2]);assert np.array_equal(pic[:,:,:3][mask].view(np.uint32),bg[mask].view(np.uint32))
        metrics["outside_pixels"]+=int(mask.sum())
        metrics["changed_pixels"]+=int(np.any(pic[:,:,:3]!=bg,axis=2).sum())
        pics.append(pic);outside.append(mask);clear.append(bg)
    return metrics,pics,outside,clear
def sdk_hero(c,i):
    hero=[];veil=[]
    for y in range(c["height"]):
        for x in range(c["width"]):
            if (x+y+i)%5==0:hero.append([(3.25,3.25,1.,.5,.875,1.,.35,.1,.8)])
            elif (x+y+i)%5==1:hero.append([(1.5,1.5,.75,.25,.5,.4,.3,.1,.25)])
            elif (x+y+i)%5==2:hero.append([(6.,6.,1.,1.,1.,1.,.25,.9,.125)])
            else:hero.append([])
            veil.append([(2.75,4.125,.2,.5,.8,.3,0.,0.,0.)] if (x+y+i)%4==0 else [])
    return hero,veil
def run(call,out):
    out.mkdir(parents=True,exist_ok=False);c=cfg();paths=[]
    for i in range(2):
        path=out/f"original-{i}.kdvol";field_author(path,c,FIRST+i,test_field(c,i));paths.append(path)
    saved={p:sha(p) for p in paths};project=call("get_project");history=call("history_list")
    d=out/"native-volume";q=request(c,paths,d);r=call(TOOL,**q);metrics,rows,cr=check_volume(r,d,c,paths)
    # Standard alternate codec and truly empty all-sample output.
    d2=out/"native-uncompressed";r2=call(TOOL,**request(c,paths,d2,"none"));m2,_,_=check_volume(r2,d2,c,paths)
    assert m2==metrics
    d0=out/"empty-original.kdvol";K=c["grid"]["dimensions"];field_author(d0,c,FIRST,np.zeros((K[2],K[1],K[0],7),np.float32))
    ed=out/"empty-native";er=call(TOOL,**request(c,[d0],ed));em,_,_=check_volume(er,ed,c,[d0]);assert em["native_records"]==0 and em["empty_rays"]==W*H
    src=[];backs=[]
    for i in range(2):
        hero,veil=sdk_hero(c,i);fl=out/f"hero-{i}.exr";ve=out/f"holdout-{i}.exr";hero_author(fl,hero,"Flare",c,i);hero_author(ve,veil,"Veil",c,i)
        src.append(dict(Core=d/f"frame_{FIRST+i:08}.exr",Flare=fl,Veil=ve))
        bg=np.tile(np.array([.125,.5,1.25],np.float32),(H,W,1));bg[0,0]=(-0.,.25,-0.)
        b=out/f"back-{i}.exr";write_background(b,bg,np.ones((H,W),np.float32),attrs=tag(i));backs.append(b)
    jd=out/"deep-joint";jr=call(JOIN,**joint_request(c,src,backs,jd));jm,pics,_,_=check_joint(jr,jd,c,src,backs,cr)
    assert jm["partial_depth_hero_pixels"]>0
    for p in d.rglob("*"):
        if p.is_file():saved[p]=sha(p)
    negative=[]
    def refuse(label,args,needle):
        try:call(TOOL,**args)
        except RuntimeError as e:assert any(s in str(e) for s in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(args["output_dir"])!=d:assert not Path(args["output_dir"]).exists()
        assert call("get_project")==project and call("history_list")==history and not list(out.glob(".kimo-deep-delivery-*"))
        negative.append(label)
    def edited(label,**kv):
        x=request(c,paths,out/label);x.update(kv);return x
    refuse("occupied",q,"destination exists")
    refuse("wrong-model",edited("wrong-model",field_model="unknown"),"profile")
    refuse("wrong-camera",edited("wrong-camera",camera_model="unknown"),"profile")
    refuse("unknown-scatter",edited("unknown-scatter",scattering=True),("unknown field","unknown argument"))
    refuse("invalid-grid",edited("invalid-grid",grid=dict(GRID,origin_ticks=[-7,-5,0])),"positive camera-forward")
    refuse("excessive-slope",edited("excessive-slope",camera_slope_shift=0),"bounded aggregate exact ray visits")
    x=edited("wrong-sha");x["frames"][0]["sha256"]="0"*64;refuse("wrong-sha",x,"SHA256 mismatch")
    x=edited("wrong-length");x["frames"][0]["bytes"]-=1;refuse("wrong-length",x,"complete byte count")
    x=edited("wrong-frame");x["frames"][0]["frame"]+=1;refuse("wrong-frame",x,"contiguous exact source field frames")
    x=edited("wrong-config",camera_slope_shift=4);refuse("wrong-config",x,"header/configuration")
    for name,offset,raw,needle in [
        ("wrong-magic",0,b"BAD!", "header/configuration"),("wrong-clock-header",24,struct.pack("<i",25),"header/configuration"),
        ("wrong-config-hash",32,b"X"*32,"header/configuration"),("negative-sigma",64,struct.pack("<f",-1.),"nonnegative"),
        ("nonfinite-sigma",64,struct.pack("<f",float("nan")),"nonnegative"),("nonfinite-emission",64+16,struct.pack("<f",float("inf")),"finite signed RGB emission"),
        ("excessive-sigma",64,struct.pack("<f",1e6),"nonnegative")]:
        p0=out/(name+".kdvol");b=bytearray(paths[0].read_bytes());b[offset:offset+len(raw)]=raw;p0.write_bytes(b)
        refuse(name,request(c,[p0,paths[1]],out/name),needle)
    if os.name=="posix":
        p0=out/"alias.kdvol";os.link(paths[0],p0)
        refuse("source-hardlink",request(c,[paths[0],p0],out/"hardlink-refused"),"same physical original file reused")
        p1=out/"symlink.kdvol";os.symlink(paths[0],p1)
        refuse("source-symlink",request(c,[p1],out/"symlink-refused"),"regular nonsymlink")
    def tiny(label,grid,words,needle,w=1,h=1,s=2):
        cc=cfg(w,h,grid,s);ff=out/(label+".kdvol");field_author(ff,cc,FIRST,np.array(words,np.float32).reshape(1,1,1,7))
        refuse(label,request(cc,[ff],out/label),needle)
    small=dict(dimensions=[1,1,1],origin_ticks=[-1,-1,2],cell_ticks=[2,2,1],position_shift=20)
    tiny("extinction-underflow",small,[2.**-149,0.,0.,0.,0.,0.,0.],"extinction collapses")
    tiny("emission-underflow",small,[0.,0.,0.,0.,2.**-149,0.,0.],"representable native FLOAT radiance")
    big=dict(dimensions=[1,1,1],origin_ticks=[-1,-1,2],cell_ticks=[2,2,4],position_shift=0)
    tiny("extinction-opaque",big,[10000.,0.,0.,0.,0.,0.,0.],"extinction collapses")
    tiny("emission-overflow",big,[0.,0.,0.,0.,float(np.finfo(np.float32).max),0.,0.],"representable native FLOAT radiance")
    collapse=dict(dimensions=[1,1,1],origin_ticks=[409203,-1,102401],cell_ticks=[1,2,1],position_shift=0)
    tiny("depth-float-collapse",collapse,[1.,1.,1.,1.,1.,1.,1.],"FLOAT endpoint collapse",1024,1,8)
    # A genuinely occupied grazing interval survives FLOAT endpoint
    # rounding, but its physical homogeneous depth span is stretched >54x.
    # Unlike collapse, a simple end>front gate cannot detect this. External
    # exact slab oracle verifies both physical events and native words.
    severe_grid=dict(dimensions=[2,2,4],origin_ticks=[633658,685471,716978],cell_ticks=[1,1,1],position_shift=0)
    severe=cfg(906,980,severe_grid,10);ef=np.zeros((4,2,2,7),np.float32);ef[1,1,0]=[1.,1.,1.,1.,1.,1.,1.]
    hits,_=candidates(severe,905,0);a,b,ix=next(t for t in hits if t[2]==(1,1,0))
    assert a==F(701923328,979) and b==F(648866816,905)
    za,zb=rounded(a),rounded(b);assert za==716979.875 and zb==716979.9375
    stretch=(F(float(zb))-F(float(za)))/(b-a);assert stretch>54
    efp=out/"span-distortion-original.kdvol";field_author(efp,severe,FIRST,ef)
    refuse("surviving-native-span-distortion",request(severe,[efp],out/"span-distortion-refused"),"native FLOAT relative depth span distortion exceeds 1%")
    assert all(sha(p)==h for p,h in saved.items())
    evidence=dict(sdk=exr.__version__,sdk_deep_state=SDK_DEEP_STATE,native=metrics,alternate_codec_raw_equivalent=True,empty_native=em,joint=jm,refusals=negative,refused_surviving_native_span_distortion_ratio=float(stretch))
    (out/"evidence.json").write_text(json.dumps(evidence,indent=2));return evidence
if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument("--mcp",type=Path,required=True);ap.add_argument("--out",type=Path,required=True);a=ap.parse_args()
    sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
    with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

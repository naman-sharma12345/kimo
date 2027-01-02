#!/usr/bin/env python3
"""External SDK original independent deep asset-version turnover and raw
source subsequences, with a 200-digit independent complete optical oracle."""
import argparse,hashlib,json,struct,sys,tempfile
from decimal import Decimal as D,localcontext
from fractions import Fraction
from pathlib import Path
import numpy as np
import OpenEXR as exr
from deep_object_sequence_reference import ROOT,FIRST,RATE,IDS,replay,manifest,sha
from deep_delivery_reference import bits,dtype,raw_attrs
from chromatic_object_grade_reference import rec
from chromatic_finish_reference import COLOR,PROFILE,write_background,read_rgb,read_beauty
from chromatic_id_partitions_reference import author as veil_author
from chromatic_light_group_shot_reference import projection,finish_request
from chromatic_deep_shutter_reference import optical,rounded,LEDGERS
from chromatic_density_reference import selected_mask

TOOL="replace_verified_chromatic_deep_object_sequence"
MODEL="reviewed_selective_native_chromatic_deep_render_patch_v1"
CONTRACT="reviewed_unculled_independent_native_camera_samples"
BASE_ROLE="original_unculled_camera_scene"
DONOR_ROLE="selected_only_unculled_camera_asset_patch"
RESULT_ROLE="verified_selective_native_camera_scene"
UNITS="scene_units"
SELECT=[dict(asset="hero",material="red"),dict(asset="wake",material="foam")]
SELECTED={IDS[0],IDS[2]}
EXTRA=("aux.half","aux.float","aux.word")
NAMES=("Z","ZBack","AR","AG","AB","A","R","G","B")
W,H=8,3
FIX=ROOT/"crates/kimo-core/tests/fixtures/deep/asset_patch"
TINY=float(np.nextafter(np.float32(0.),np.float32(1.)))

def selected_digest(ids=SELECTED):
    h=hashlib.sha256(b"kimo-native-deep-patch-selection-v1")
    h.update(b"\2");h.update(struct.pack("<Q",len(ids)))
    for n in sorted(ids):h.update(struct.pack("<Q",n))
    return h.hexdigest()
def projection_id(i):
    return hashlib.sha256(f"independently reviewed camera projection and depth calibration frame {FIRST+i}".encode()).hexdigest()
def tags(role,i):
    v=dict(kimoDeepPatchCameraId=projection_id(i),kimoDeepPatchDepthUnits=UNITS,kimoDeepPatchContract=CONTRACT,kimoDeepPatchSourceRole=role,kimoPlateFrame=FIRST+i,kimoPlateRateNum=RATE["num"],kimoPlateRateDen=RATE["den"],framesPerSecond=Fraction(RATE["num"],RATE["den"]))
    if role!=BASE_ROLE:v["kimoDeepPatchSelectionSHA"]=selected_digest()
    return v
def record(z,b,alpha,rgb,id_,salt):
    # Deliberately opaque AOVs, not optical inputs: signed-zero, NaN payload
    # and UINT high words are independently verified from SDK native buffers.
    return rec(z,b,alpha,rgb,id_), (0x7e01+salt%31 if salt%3==0 else 0x8000 if salt%3==1 else 0x3c00+salt%64,
        0x7fc00001+salt%511 if salt%3==0 else 0x80000000 if salt%3==1 else 0x3f800000+salt%1024,
        0xdead0000+salt%65536)
def author(path,grid,role,i=0,w=W,h=H,storage=None,man=None):
    if storage is None:storage="tile" if (i+int(role==DONOR_ROLE))%2 else "scan"
    native={n:np.empty((h,w),object) for n in (*NAMES,"objectid0","objectid1",*EXTRA)}
    for p,row in enumerate(grid):
        for k,n in enumerate(NAMES):
            native[n].flat[p]=np.array([r[0][k] for r in row],np.float16 if n=="ZBack" else np.float32)
        ids=[IDS[r[0][-1]] if r[0][-1] in range(len(IDS)) else r[0][-1] for r in row]
        for n,words in (("objectid0",[x&0xffffffff for x in ids]),("objectid1",[x>>32 for x in ids])):
            native[n].flat[p]=np.array(words,np.uint32)
        for k,(n,d,t) in enumerate(zip(EXTRA,(np.uint16,np.uint32,np.uint32),(np.float16,np.float32,np.uint32))):
            native[n].flat[p]=np.array([r[1][k] for r in row],d).view(t)
    # Nonempty rows establish native type. Typed empty buffers everywhere are
    # used for an intentionally entirely empty selected donor.
    head=dict(COLOR,type=exr.deeptile if storage=="tile" else exr.deepscanline,
        compression=exr.ZIPS_COMPRESSION if storage=="tile" else exr.NO_COMPRESSION,
        kimoDeepChromatic=PROFILE,kimoAlphaMode="component_associated",idManifest=manifest() if man is None else man,**tags(role,i))
    if storage=="tile":
        tile=exr.TileDescription();tile.xSize=min(64,w);tile.ySize=min(32,h);tile.mode=exr.ONE_LEVEL;head["tiles"]=tile
    exr.File(head,{n:exr.Channel(n,a,1,1,n not in "RGB") for n,a in native.items()}).write(str(path))
def add_state(path,state=0):
    # Standard wire attribute, independent of native parser. The Python SDK
    # does not expose DeepImageState, but decodes its native original samples.
    raw=path.read_bytes();pos=8
    while raw[pos]!=0:
        pos=raw.index(b"\0",pos)+1
        pos=raw.index(b"\0",pos)+1
        n=struct.unpack_from("<I",raw,pos)[0];pos+=4+n
    n=struct.unpack("<i",raw_attrs(path)[b"chunkCount"][1])[0]
    a=b"deepImageState\0deepImageState\0"+struct.pack("<I",1)+bytes([state]);offset=pos+1
    old=struct.unpack_from("<"+"Q"*n,raw,offset)
    dest=raw[:pos]+a+raw[pos:offset]+struct.pack("<"+"Q"*n,*[x+len(a) for x in old])+raw[offset+8*n:]
    path.write_bytes(dest)
def fixture(i):
    clr=(0.,)*4;op=(1.,)*4
    b=[
       [record(4,4,op,(.25,.5,.75),1,1),record(1,1,op,(1.,0.,0.),0,2)], # Remove opaque hero and reveal untouched rear.
       [], # New original donor appears in a previously empty ray.
       [record(2,2,op,(2.,.125,.25),1,3),record(1,1,op,(.125,.5,.75),0,4)],
       [record(3,8,(.25,.75,.125,.5),(.25,.5,-.125),1,5),record(1,6,(.75,.5,.25,.25),(.75,.25,.25),2,6),record(4,4,(.5,.125,.25,.75),(.25,-.25,.5),3,7)],
       [record(1,1,clr,(2.**75,-0.,TINY),3,8),record(2,2,clr,(4.,0.,0.),0,9)],
       [record(1,1,op,(.125,.25,.5),1,10),record(4,4,op,(3.,2.,1.),0,11)],
       [record(2,2,clr,(-0.,-0.,-0.),3,12),record(3,3,clr,(.5,-.25,.125),2,13)],
       [record(1,1,op,(.25,.5,.125),0,14)],
    ]
    d=[
       [],[record(2,2,(.5,.25,.75,.125),(.25,.125,.75),0,20)],
       [record(2,2,(1.,1.,.25,.5),(.5,1.,.125),0,21)], # actual simultaneous point tie
       [record(2,7,(.125,.5,.875,.75),(.125,.5,1.),2,22),record(4,4,(.25,.5,.75,.125),(.5,.125,.25),0,23)],
       [record(4,4,clr,(-2.**75,0.,0.),2,24),record(2,2,clr,(1.,0.,0.),0,25)], # unrounded HDR signed cancellation to +1
       [record(4,4,op,(12.,3.,2.),0,26)], # behind retained same-low-word foreground
       [record(3,3,clr,(-0.,+0.,-0.),2,27),record(2,2,clr,(.125,.25,.5),0,28)], # unchanged native signed words
       [], # fully empty result ray
    ]
    base=[list(b[(p+i)%8]) for p in range(W*H)]
    donor=[list(d[(p+i)%8]) for p in range(W*H)]
    # Original unsorted order and multiplicity deliberately retained.
    if i==1:base=[list(reversed(p)) for p in base];donor=[list(reversed(p)) for p in donor]
    if i==2:donor=[[] for _ in donor] # actual complete empty replacement removes selected old records
    return base,donor
def controls(folder,i,w=W,h=H,bg=None):
    veil=folder/f"veil-{i}.exr";grid=[[rec(16.,16.,(0.,)*4,(0.,)*3,0)]]+[[]]*(w*h-1)
    veil_author(veil,grid,"Veil",w,h,i,True)
    back=folder/f"back-{i}.exr"
    if bg is None:
        bg=np.zeros((h,w,3),np.float32);bg[:]=(.25,.125,.5);bg.reshape(-1,3)[(4-i)%8::8]=0.
    write_background(back,bg,np.ones((h,w),np.float32),attrs=dict(kimoPlateFrame=FIRST+i))
    return veil,back
def generate(folder):
    folder.mkdir(parents=True,exist_ok=True)
    for i in range(3):
        b,d=fixture(i)
        author(folder/f"base-{i}.exr",b,BASE_ROLE,i);author(folder/f"donor-{i}.exr",d,DONOR_ROLE,i)
        controls(folder,i)
def request(base,donor,out,w=W,h=H):
    return dict(output_dir=str(out),width=w,height=h,first_frame=FIRST,rate=RATE,gamut=0,reference_white_nits=100.,association="component_associated_scene_linear",
        overlap_model="homogeneous_optical_depth",coincident_points="simultaneous_optical_samples",id_channel="objectid0",id_high_channel="objectid1",selection=list(reversed(SELECT)),
        native_aov_channels=list(reversed(EXTRA)),camera_depth_units=UNITS,replacement_contract=CONTRACT,compression="zips",
        frames=[dict(frame=FIRST+i,source_path=str(b),bytes=b.stat().st_size,sha256=sha(b),camera_projection_id=projection_id(i),replacement=dict(source_path=str(d),bytes=d.stat().st_size,sha256=sha(d))) for i,(b,d) in enumerate(zip(base,donor,strict=True))])
def wire_spec(path,index=None):
    q=native_attrs(path,index)[b"channels"][1];at=0;result={}
    while q[at]!=0:
        end=q.index(b"\0",at);n=q[at:end].decode();kind,linear,x,y=struct.unpack_from("<iB3xii",q,end+1);at=end+17
        result[n]=(exr.PixelType(kind),linear,x,y)
    return result
def original(path,index=0):
    with exr.File(str(path),separate_channels=True) as f:
        part=f.parts[index];h=part.header;c=part.channels
        sp=wire_spec(path,index if len(f.parts)>1 else None)
        assert set(sp)==set(c)
        # Python SDK reports NUM_PIXELTYPES for an entirely empty deep plane;
        # its exact on-disk channel declaration remains independently read.
        assert all((v.type()==sp[n][0] or v.type()==exr.NUM_PIXELTYPES) and (v.pLinear,v.xSampling,v.ySampling)==sp[n][1:] for n,v in c.items())
        g=h["idManifest"][0];ids={e.id():dict(zip(g.getComponents(),e.text())) for e in g};picked={k for k,v in ids.items() if v in SELECT};assert picked==SELECTED
        vals={n:v.pixels.copy() for n,v in c.items()}
        for p,a in enumerate(vals["A"].flat):
            if a is not None:
                assert all((int(lo)|int(hi)<<32) in ids for lo,hi in zip(vals["objectid0"].flat[p],vals["objectid1"].flat[p],strict=True))
    return sp,vals
def mask_arrays(spec,a,pick):
    result={n:np.empty(v.shape,object) for n,v in a.items()}
    for i,v in enumerate(a["A"].flat):
        m=selected_mask(a,i,SELECTED)
        for n in spec:
            result[n].flat[i]=None if v is None else a[n].flat[i][m==pick]
    return result
def concatenate(spec,a,b):
    result={n:np.empty(v.shape,object) for n,v in a.items()}
    for n in spec:
        for i,(x,y) in enumerate(zip(a[n].flat,b[n].flat,strict=True)):
            result[n].flat[i]=np.concatenate([v for v in (x,y) if v is not None],dtype=dtype(spec[n][0])) if (x is not None or y is not None) else None
    return result
def proof(spec,a):
    counts=hashlib.sha256();planes={n:hashlib.sha256() for n in spec};total=0
    for i,v in enumerate(a["A"].flat):
        n=0 if v is None else len(v);counts.update(struct.pack("<I",n));total+=n
        for k,h in planes.items():
            if n:h.update(bits(a[k].flat[i],spec[k][0]))
    return dict(pixel_sample_counts_u32le_sha256=counts.hexdigest(),native_planes_sha256={n:h.hexdigest() for n,h in planes.items()},sample_records=total)
def expected(base,donor,bi=0,di=0):
    spec,b=original(base,bi);ds,d=original(donor,di);assert spec==ds
    assert all(selected_mask(d,i,SELECTED).all() for i in range(d["A"].size))
    kept=mask_arrays(spec,b,False);removed=mask_arrays(spec,b,True);merged=concatenate(spec,kept,d)
    return spec,b,d,kept,removed,merged
def optical_rows(a):
    names=("Z","ZBack","AR","AG","AB","A","R","G","B")
    return [[("Core",*(float(a[n].flat[i][j]) for n in names)) for j in range(len(v))] if v is not None else [] for i,v in enumerate(a["A"].flat)]
def native_attrs(path,index):
    if index is None:return raw_attrs(path)
    from deep_reference import packed_deep_parts
    return packed_deep_parts(path)[1][index]
def check(r,out,bases,donors,bi=None,di=None):
    m=json.loads((out/"manifest.json").read_text());p=json.loads((out/"provenance.json").read_text())
    assert p==r["proof"] and m==r["package"]["manifest"] and p["model"]==MODEL
    assert p["selected_identity_sha256"]==selected_digest()
    for n in ("manifest","provenance"):assert sha(out/(n+".json"))==r["package"][n+"_sha256"]
    counts=dict(base_records=0,removed_selected_records=0,retained_base_records=0,inserted_donor_records=0,output_records=0,native_words_exact=0,retained_base_words_exact=0,inserted_donor_words_exact=0,empty_result_rays=0,new_donor_only_rays=0,removed_to_empty_rays=0,donor_empty_frames=0)
    files=[];original_rows=[];updated_rows=[]
    for i,(b,d,mf,pf) in enumerate(zip(bases,donors,m["frames"],p["frames"],strict=True)):
        spec,base,donor,kept,removed,want=expected(b,d,bi or 0,di or 0);dst=out/mf["file"]
        assert sha(dst)==mf["sha256"] and dst.stat().st_size==mf["bytes"]
        got_spec,got=original(dst);assert got_spec==spec
        actual=proof(spec,got);old=proof(spec,base);drop=proof(spec,removed);keep=proof(spec,kept);new=proof(spec,donor)
        assert old==pf["base_original_raw"] and drop==pf["base_removed_selected_raw"] and keep==pf["base_retained_original_raw"] and new==pf["replacement_original_raw"]
        assert proof(spec,want)==actual==pf["expected_output_raw"]==pf["reopened_output_raw"]
        assert proof(spec,mask_arrays(spec,got,False))==keep==pf["reopened_retained_base_raw"]
        assert proof(spec,mask_arrays(spec,got,True))==new==pf["reopened_inserted_donor_raw"]
        ba=native_attrs(b,bi);da=native_attrs(d,di);oa=raw_attrs(dst)
        for k in (b"channels",b"idManifest",b"chromaticities",b"colorInteropID",b"whiteLuminance",b"adoptedNeutral",b"framesPerSecond",b"kimoAlphaMode",b"kimoDeepChromatic",b"kimoPlateFrame",b"kimoPlateRateNum",b"kimoPlateRateDen",b"kimoDeepPatchCameraId",b"kimoDeepPatchDepthUnits",b"kimoDeepPatchContract"):
            if k in ba:assert ba[k]==da[k]==oa[k],k
        assert oa[b"kimoDeepPatchSourceRole"][1].decode()==RESULT_ROLE and oa[b"kimoDeepPatchSelectionSHA"][1].decode()==selected_digest()
        assert b"deepImageState" not in oa and sha256_attr(ba)==pf["id_manifest_original_compressed_attribute_sha256"]
        def n(x):return len(x) if x is not None else 0
        for j,(a0,a1,a2,a3) in enumerate(zip(base["A"].flat,kept["A"].flat,donor["A"].flat,want["A"].flat,strict=True)):
            nk,nd,nw=n(a1),n(a2),n(a3);assert nk+nd==nw
            counts["empty_result_rays"]+=int(nw==0);counts["new_donor_only_rays"]+=int(n(a0)==0 and nd>0);counts["removed_to_empty_rays"]+=int(n(a0)>0 and nw==0)
            for k,ty in spec.items():
                x=got[k].flat[j];y=want[k].flat[j]
                assert n(x)==nw
                if nw:
                    assert bits(x,ty[0])==bits(y,ty[0]),(k,j)
                    if nk:assert bits(x[:nk],ty[0])==bits(kept[k].flat[j],ty[0])
                    if nd:assert bits(x[nk:],ty[0])==bits(donor[k].flat[j],ty[0])
                counts["native_words_exact"]+=nw;counts["retained_base_words_exact"]+=nk;counts["inserted_donor_words_exact"]+=nd
        for k,v in (("base_records",old),("removed_selected_records",drop),("retained_base_records",keep),("inserted_donor_records",new),("output_records",actual)):counts[k]+=v["sample_records"]
        counts["donor_empty_frames"]+=int(new["sample_records"]==0)
        files.append(dst);original_rows.append(optical_rows(base));updated_rows.append(optical_rows(want))
    assert counts["base_records"]-counts["removed_selected_records"]+counts["inserted_donor_records"]==counts["output_records"]
    assert counts["retained_base_words_exact"]+counts["inserted_donor_words_exact"]==counts["native_words_exact"]
    assert counts["base_records"]+counts["inserted_donor_records"]==p["aggregate_original_base_and_donor_samples"]
    return counts,files,original_rows,updated_rows
def sha256_attr(a):return hashlib.sha256(a[b"idManifest"][1]).hexdigest()
def optical_finish(call,core,veils,backs,rows,dest,w,h):
    # Native W32 ordinary finish means no output deep-state or AOV assumption.
    # Expected words come DIRECTLY from independently selected ORIGINAL source
    # records, not from the new native output's data or its reported ledger.
    projected=[projection(call,p,dest.parent/f"{dest.name}-base-{i}.exr") for i,p in enumerate(core)]
    r=call("render_verified_chromatic_deep_contribution_sequence",**finish_request(projected,veils,backs,dest,w,h))
    m=r["package"]["manifest"];pics=[];metrics=dict(beauty_words=0,beauty_exact=0,beauty_max_ulps=0,utility_words=0,utility_exact=0,utility_max_ulps=0)
    def compare(got,want,kind):
        aa=got.view(np.uint32);bb=want.view(np.uint32);delta=np.abs(aa.astype(np.int64)-bb.astype(np.int64));delta[got==want]=0
        assert int(delta.max())<=2,(kind,int(delta.max()),got.flat[delta.argmax()],want.flat[delta.argmax()])
        metrics[kind+"_words"]+=got.size;metrics[kind+"_exact"]+=int((aa==bb).sum());metrics[kind+"_max_ulps"]=max(metrics[kind+"_max_ulps"],int(delta.max()))
    for rr,b,mf in zip(rows,backs,m["frames"],strict=True):
        bg=read_rgb(b)[0].reshape(-1,3)
        want=[];utility={}
        for ray,back in zip(rr,bg,strict=True):
            # Zero absorption holdout is separately authored, no optical
            # effect; no original donor/base data needed from native output.
            l,t,ledger=optical(ray)
            with localcontext() as ctx:
                ctx.prec=200
                want.append((*[rounded(l[k]+t[k]*D(float(back[k]))) for k in range(3)],np.float32(1.)))
                vals={"joint."+c:rounded(l[k]) for k,c in enumerate("RGB")}
                vals.update({"ray.T"+c:rounded(t[k]) for k,c in enumerate("RGBA")})
                vals.update({n:rounded(v) for n,v in zip(LEDGERS,ledger,strict=True) if not n.startswith(("rad.Flare.","abs.Flare."))})
                for k,v in vals.items():utility.setdefault(k,[]).append(v)
        beauty=read_beauty(dest/"beauty"/mf["file"]);compare(beauty,np.array(want,np.float32).reshape(h,w,4),"beauty");pics.append(beauty)
        with exr.File(str(dest/mf["file"]),separate_channels=True) as f:
            ch=f.channels();assert set(ch)==set(utility)
            for n,v in ch.items():compare(v.pixels,np.array(utility[n],np.float32).reshape(h,w),"utility")
    return r,pics,metrics
def sdk_multipart(path,parts):
    # True standard external SDK mixed deep storage, independent of Kimo.
    with exr.File(str(parts[0][1]),separate_channels=True) as f,exr.File(str(parts[1][1]),separate_channels=True) as g:
        result=[]
        for (n,_),src in zip(parts,(f,g),strict=True):
            h=dict(src.header());h.pop("name",None)
            c={k:exr.Channel(k,v.pixels.copy(),1,1,v.pLinear) for k,v in src.channels().items()}
            result.append(exr.Part(h,c,n))
        exr.File(result).write(str(path))
def run(call,out):
    out.mkdir(parents=True,exist_ok=False)
    b=[FIX/f"base-{i}.exr" for i in range(3)];d=[FIX/f"donor-{i}.exr" for i in range(3)]
    veils=[FIX/f"veil-{i}.exr" for i in range(3)];backs=[FIX/f"back-{i}.exr" for i in range(3)]
    prior={p:sha(p) for p in b+d+veils+backs}
    dest=out/"native-patch";q=request(b,d,dest);r=call(TOOL,**q);metrics,edited,old,new=check(r,dest,b,d)
    assert metrics["donor_empty_frames"]==1 and metrics["new_donor_only_rays"] and metrics["removed_to_empty_rays"]
    rf,pictures,finish=optical_finish(call,edited,veils,backs,new,out/"native-finish",W,H)
    assert pictures[0][0,0,0]==.25 and pictures[0][0,4,0]==1. and pictures[0][0,5,0]==.125
    # Retain independently SDK-authored original payload bytes and only
    # append actual standard source state metadata; output cannot claim it.
    state_b=out/"state-base.exr";state_d=out/"state-donor.exr"
    state_b.write_bytes(b[0].read_bytes());state_d.write_bytes(d[0].read_bytes())
    add_state(state_b);add_state(state_d)
    assert raw_attrs(state_b)[b"deepImageState"][1]==raw_attrs(state_d)[b"deepImageState"][1]==b"\0"
    state_dest=out/"state-originals";call(TOOL,**request([state_b,*b[1:]],[state_d,*d[1:]],state_dest))
    assert all((state_dest/p.name).read_bytes()==p.read_bytes() for p in dest.glob("*.exr"))
    # Reviewed distinct standard multipart originals with explicitly named
    # selected parts and independently different file-order positions.
    mb=[];md=[]
    for i,(bb,dd) in enumerate(zip(b[:2],d[:2],strict=True)):
        x=out/f"multipart-base-{i}.exr";y=out/f"multipart-donor-{i}.exr"
        sdk_multipart(x,[("Aux Donor",dd),("Base",bb)])
        sdk_multipart(y,[("Replacement",dd),("Aux Base",bb)])
        mb.append(x);md.append(y)
    mp_dest=out/"multipart-patch";mp=request(mb,md,mp_dest);mp.update(source_part_index=1,base_part_name="Base")
    for f in mp["frames"]:f["replacement"].update(source_part_index=0,source_part_name="Replacement")
    mr=call(TOOL,**mp);mp_metrics,mp_paths,_,_=check(mr,mp_dest,mb,md,bi=1,di=0)
    assert all(p.read_bytes()==(dest/p.name).read_bytes() for p in mp_paths)
    proj=call("get_project");hist=call("history_list");saved={p:sha(p) for p in dest.rglob("*") if p.is_file()};neg=[]
    def refuse(label,args,needle):
        try:call(TOOL,**args)
        except RuntimeError as e:assert any(n in str(e) for n in ((needle,) if isinstance(needle,str) else needle)),(label,e)
        else:raise AssertionError(label)
        if Path(args["output_dir"])!=dest:assert not Path(args["output_dir"]).exists()
        assert call("get_project")==proj and call("history_list")==hist and not list(out.glob(".kimo-deep-delivery-*"))
        neg.append(label)
    refuse("no-clobber",q,"destination exists")
    for name,needle,edit in [
      ("wrong-camera","camera projection/depth units",lambda q:q["frames"][0].update(camera_projection_id="0"*64)),
      ("wrong-depth-units","camera projection/depth units",lambda q:q.update(camera_depth_units="meters")),
      ("wrong-unculled-contract","independent unculled original contract",lambda q:q.update(replacement_contract="visible-only")),
      ("unbound-extra-aov","requires exactly native",lambda q:q.update(native_aov_channels=["aux.half","aux.word"])),
      ("stale-donor","SHA256",lambda q:q["frames"][2]["replacement"].update(sha256="0"*64)),
      ("original-reused","path reused across roles or frames",lambda q:q["frames"][1].update(replacement=q["frames"][0]["replacement"])),
      ("wrong-full-selection","full selected identity contract",lambda q:q.update(selection=[SELECT[0]])),
      ("wrong-part-name","multipart requires",lambda q:q["frames"][0]["replacement"].update(source_part_name="Patch")),
    ]:
        e=request(b,d,out/name);edit(e);refuse(name,e,needle)
    refuse("result-is-not-original",request(edited,d,out/"repeated"),"original unculled base must not claim")
    bad_mp=json.loads(json.dumps(mp));bad_mp["output_dir"]=str(out/"wrong-actual-multipart-name");bad_mp["frames"][0]["replacement"]["source_part_name"]="Aux Base"
    refuse("wrong-actual-multipart-name",bad_mp,"actual selected exact part name")
    for name,src,role,needle in [
       ("nonselected-same-low-word",d[0],"donor","nonselected full original identity"),
       ("undeclared-donor-identity",d[0],"donor","undeclared full native identity"),
       ("empty-donor-unbound-selection",d[2],"donor","full selected identity contract"),
       ("changed-manifest",d[0],"donor","same complete compressed IDManifest"),
       ("changed-native-declaration",d[0],"donor","exact matching complete original native channel declarations"),
       ("bad-original-hidden-depth",b[0],"base","invalid original native deep replacement depth"),
       ("invalid-donor-component-opacity",d[0],"donor","invalid original native deep replacement component/general opacity"),
       ("nonfinite-donor-optical-radiance",d[0],"donor","nonfinite selected chromatic optical sample"),
       ("missing-physical-identity",d[0],"donor","camera projection/depth units"),
       ("wrong-donor-clock",d[0],"donor","frame/clock marker contradicts"),
       ("donor-precomposited-role",d[0],"donor","independent role"),
    ]:
        bad=out/(name+".exr")
        if name=="empty-donor-unbound-selection":
            raw=src.read_bytes();old=selected_digest().encode();assert raw.count(old)==1
            bad.write_bytes(raw.replace(old,b"0"*64))
            dd=list(d);dd[2]=bad
            refuse(name,request(b,dd,out/name),needle)
            continue
        with exr.File(str(src),separate_channels=True) as f:
            h=f.header();c=f.channels()
            if name=="nonselected-same-low-word":c["objectid1"].pixels.flat[1][0]=IDS[1]>>32
            elif name=="undeclared-donor-identity":c["objectid1"].pixels.flat[1][0]=0x1234
            elif name=="changed-manifest":h["idManifest"]=manifest(changed=True)
            elif name=="changed-native-declaration":
                o=c["aux.float"];c["aux.float"]=exr.Channel("aux.float",o.pixels,1,1,not o.pLinear)
            elif name=="bad-original-hidden-depth":c["ZBack"].pixels.flat[0][1]=np.float16(.5) # removed old selected sample still audited
            elif name=="invalid-donor-component-opacity":c["AG"].pixels.flat[1][0]=1.25
            elif name=="nonfinite-donor-optical-radiance":c["R"].pixels.flat[1][0]=np.float32(np.inf)
            elif name=="missing-physical-identity":del h["kimoDeepPatchCameraId"]
            elif name=="wrong-donor-clock":h["kimoPlateFrame"]+=1
            else:h["kimoDeepPatchSourceRole"]="visible_only_precomposited"
            # SDK's all-empty channels may infer types only from typed empty
            # buffers; normalize the decoded absent arrays explicitly.
            for k,o in list(c.items()):
                if all(v is None for v in o.pixels.flat):
                    a=o.pixels.copy()
                    for j in range(a.size):a.flat[j]=np.empty(0,dtype=dtype(o.type()))
                    c[k]=exr.Channel(k,a,1,1,o.pLinear)
            exr.File(h,c).write(str(bad))
        i=2 if name=="empty-donor-unbound-selection" else 0
        bb=list(b);dd=list(d);(bb if role=="base" else dd)[i]=bad
        refuse(name,request(bb,dd,out/name),needle)
    # Each independent original ray individually fits the native limit, but
    # their valid splice does not. Reject before writing any new output ray.
    crowd_b=out/"crowded-base.exr";crowd_d=out/"crowded-donor.exr"
    author(crowd_b,[[record(1.,1.,(0.,)*4,(0.,)*3,1,j) for j in range(4096)]]+[[]]*(W*H-1),BASE_ROLE,0)
    author(crowd_d,[[record(2.,2.,(0.,)*4,(0.,)*3,0,j) for j in range(4096)]]+[[]]*(W*H-1),DONOR_ROLE,0)
    refuse("combined-per-ray-bound",request([crowd_b],[crowd_d],out/"combined-per-ray-bound"),"combined per-ray sample limit")
    assert all(sha(p)==h for p,h in (prior|saved).items())
    metrics.update(sdk=exr.__version__,native_camera_finish=finish,exact_removed_reveal=True,exact_hdr_cancellation=True,exact_occluded_donor=True,original_state_not_inherited=True,external_multipart_native_words_exact=mp_metrics["native_words_exact"],external_multipart_native_bytes_equal=True,refusals=neg)
    (out/"evidence.json").write_text(json.dumps(metrics,indent=2));return metrics
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--generate",type=Path);p.add_argument("--mcp",type=Path);p.add_argument("--out",type=Path);a=p.parse_args()
    if a.generate:generate(a.generate)
    if a.mcp:
        sys.path.insert(0,str(ROOT/"examples"));from mcp_client import Kimo
        with Kimo(exe=str(a.mcp.resolve()),timeout=300) as k:print(json.dumps(run(k.call,a.out.resolve()),indent=2))

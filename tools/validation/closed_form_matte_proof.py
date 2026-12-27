#!/usr/bin/env python3
"""Controlled synthetic feather proof, not a real-footage benchmark.

prepare <out>: analytic truth, independent dense Laplacian reference,
OpenEXR SDK-authored FLOAT plates and bit-identical KIMOPX source twins.
run <actual-kimo-mcp> <out>: actual graph matte, clean plate cutout,
alpha16 delivery, new-background recomposition, SDK numeric checks.
"""
import argparse,hashlib,json,os,struct,subprocess,sys,time
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
os.environ.setdefault("OMP_NUM_THREADS","1")
import numpy as np
import OpenEXR
W,H=112,80
EPS,TOL=1e-6,1e-8
PLATES=("source","trimap","clean","replacement")
HEAD={"compression":OpenEXR.ZIP_COMPRESSION,"type":OpenEXR.scanlineimage}

def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()
def rgba(rgb,a):
    return np.concatenate((np.broadcast_to(rgb,(H,W,3)),np.broadcast_to(a,(H,W))[:,:,None]),axis=-1).astype(np.float32)
def smooth(l,r,x):
    q=np.clip((x-l)/(r-l),0,1);return q*q*(3-2*q)
def spread(mask,n):
    p=np.pad(mask,n,constant_values=False)
    return np.logical_or.reduce([p[y:y+H,x:x+W] for y in range(2*n+1) for x in range(2*n+1)])
def feather():
    y,x=np.indices((H,W),dtype=np.float64)
    x-=(W-1)/2;y-=(H-1)/2
    u=.866*x-.5*y;v=.5*x+.866*y-.0025*u*u
    t=np.clip((u+35)/78,0,1)
    width=23*np.sin(np.pi*t)**.66*(1-.22*t)
    base=smooth(-34,-29,u)*(1-smooth(40,44,u))
    core=base*smooth(-1.4,1.1,width*.65-np.abs(v))
    edge=base*smooth(-1.2,1.8,width-np.abs(v))
    line=smooth(.02,.85,.5+.5*np.cos(2*np.pi*(u-.75*np.abs(v)+.013*v*v)/3.05))
    shaft=smooth(-48,-45,u)*(1-smooth(42,44,u))*smooth(-.7,.7,1.35-np.abs(v))
    a=np.maximum(np.maximum(core,edge*(.1+.85*line)),shaft).astype(np.float32)
    fg=(a==1)&~spread(a!=1,1);bg=(a==0)&~spread(a!=0,2)
    assert fg.any() and bg.any() and ((a>0)&(a<1)).any()
    return a,np.where(fg,1,np.where(bg,0,.5)).astype(np.float32)
def dense_reference(src,tri):
    # Literal dense paper formula; independent from engine Cholesky,
    # matrix-free apply, window records and PCG.
    rgb=src[:,:,:3].astype(np.float64).reshape(-1,3);tri=tri.reshape(-1)
    unknown=np.flatnonzero(tri==.5);index=np.full(W*H,-1,dtype=np.int32)
    index[unknown]=np.arange(unknown.size)
    a=np.zeros((unknown.size,unknown.size));b=np.zeros(unknown.size)
    for y in range(H):
        for x in range(W):
            ids=np.array([j*W+i for j in range(max(0,y-1),min(H,y+2)) for i in range(max(0,x-1),min(W,x+2))])
            ix=index[ids];active=ix>=0
            if not active.any():continue
            m=ids.size;q=rgb[ids]-rgb[ids].mean(axis=0)
            cov=q.T@q/m+np.eye(3)*(EPS/m)
            l=np.eye(m)-(1+q@np.linalg.solve(cov,q.T))/m
            dest=ix[active]
            a[np.ix_(dest,dest)]+=l[np.ix_(active,active)]
            b[dest]-=l[np.ix_(active,~active)]@tri[ids[~active]]
    assert np.max(np.abs(a-a.T))<1e-8
    z=np.linalg.solve(a,b)
    residual=float(np.sqrt(np.mean((a@z-b)**2)));assert residual<1e-10
    alpha=tri.astype(np.float64).copy();alpha[unknown]=np.clip(z,0,1)
    return alpha.reshape(H,W),{"unknown_pixels":int(unknown.size),"dense_residual_rms":residual,
        "unconstrained_clipped_pixels":int(((z<0)|(z>1)).sum())}
def read_exr(p):
    with OpenEXR.File(str(p),separate_channels=True) as f:
        a=np.stack([f.channels()[n].pixels for n in "RGBA"],axis=-1)
        assert a.dtype==np.float32 and a.shape==(H,W,4) and np.isfinite(a).all()
        return a
def prepare(out):
    out.mkdir(parents=True,exist_ok=True)
    paths=[f"{n}.{ext}" for n in PLATES for ext in ("kimopx","exr")]+["reference.npz","prepared.json"]
    for n in paths:
        if (out/n).exists():raise FileExistsError(out/n)
    a,tri=feather()
    fg=np.array([1.6,.24,-.035]);bg=np.array([.045,.40,.59])
    y,x=np.indices((H,W),dtype=np.float64)
    c=.025+.12*np.exp(-((x-80)**2+(y-20)**2)/1200)
    new=np.stack([1.25*c,.3*c,1.5*c],axis=-1)
    observed=a[:,:,None]*fg+(1-a[:,:,None])*bg
    plates={"source":rgba(observed,1),"trimap":rgba(np.zeros(3),tri),"clean":rgba(bg,1),"replacement":rgba(new,1)}
    for n,v in plates.items():
        (out/f"{n}.kimopx").write_bytes(b"KIMOPX01"+struct.pack("<II",W,H)+v.astype("<f4").tobytes())
        OpenEXR.File(HEAD,{ch:v[:,:,i].copy() for i,ch in enumerate("RGBA")}).write(str(out/f"{n}.exr"))
        assert np.array_equal(read_exr(out/f"{n}.exr").view(np.uint32),v.view(np.uint32))
    dense,math=dense_reference(plates["source"],tri)
    err=float(np.max(np.abs(dense-a)));assert err<.02,err
    np.savez_compressed(out/"reference.npz",truth=a,dense=dense,fg=fg,**plates)
    report={"scope":"original synthetic fine-detail feather; exact constant RGB foreground/background color-line prior, not measured footage",
       "raster":[W,H],"sdk_version":OpenEXR.__version__,"epsilon":EPS,"tolerance":TOL,
       "dense_reference_math":math,"max_dense_vs_truth":err,
       "hard_foreground":int((tri==1).sum()),"hard_background":int((tri==0).sum()),
       "fractional_truth_pixels":int(((a>0)&(a<1)).sum()),
       "prepared_sha256":{n:sha(out/n) for n in paths if n!="prepared.json"}}
    (out/"prepared.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps(report,indent=2))

def visual(out,src,tri,matte,comp):
    from PIL import Image,ImageDraw,ImageFont
    def view(a,color):
        a=np.clip(a,0,1)
        if color:a=np.where(a<=.0031308,12.92*a,1.055*np.power(a,1/2.4)-.055)
        elif a.ndim==2:a=np.repeat(a[:,:,None],3,axis=-1)
        return Image.fromarray(np.uint8(np.round(255*a)),"RGB").resize((W*4,H*4),Image.Resampling.NEAREST)
    panels=[("1  Input composite",view(src[:,:,:3],True)),("2  Explicit trimap",view(tri,False)),
            ("3  Kimo recovered alpha",view(matte,False)),("4  Kimo new backdrop",view(comp[:,:,:3],True))]
    result=Image.new("RGB",(W*8+72,H*8+150),(16,20,29));d=ImageDraw.Draw(result)
    title=ImageFont.load_default(size=24);label=ImageFont.load_default(size=18)
    d.text((20,15),"KIMO / Controlled fine-detail trimap matting",fill=(231,239,250),font=title)
    for i,(n,img) in enumerate(panels):
        x=20+(W*4+32)*(i%2);y=75+(H*4+37)*(i//2)
        d.text((x,y-24),n,font=label,fill=(210,226,248));result.paste(img,(x,y))
    d.text((20,H*8+124),"Synthetic input; actual native Kimo outputs 3 and 4. Signed FLOAT preserved in EXR.",font=label,fill=(162,180,198))
    result.save(out/"comparison.png")

def run(binary,out):
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    prepared=json.loads((out/"prepared.json").read_text())
    for n,h in prepared["prepared_sha256"].items():assert sha(out/n)==h,n
    outputs=["source-render.exr","matte-render.exr","cutout-black.exr","recomposite.exr","cutout.kimo.json",
             "recomposite.kimo.json","proof.json","comparison.png"]
    for n in outputs:
        if (out/n).exists():raise FileExistsError(out/n)
    if list(out.glob("alpha-*.png")):raise FileExistsError("alpha delivery exists")
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    timings={}
    with Kimo(exe=str(binary),timeout=120) as k:
        c=k.call;c("new_project",width=W,height=H,fps=24)
        c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_transfer":0,"input_gamut":0,"working_gamut":0,
            "output_transfer":1,"output_gamut":0,"tone_map":False,"gamut_compress":False})
        def clip(n,start):
            track=c("add_track",name=n)["track_id"]
            asset=c("import_media",path=str(out/f"{n}.kimopx"))["asset_id"]
            return c("add_clip",track_id=track,asset_id=asset,source_type="media",start=start,duration=1)["clip_id"]
        replacement=clip("replacement",2);source=clip("source",0);trimap=clip("trimap",2);clean=clip("clean",2)
        def render(n):
            t=time.perf_counter();r=c("render_float_exr",time=.5,path=str(out/n))
            timings[n]=time.perf_counter()-t
            assert not r["output_transform_applied"] and r["encoding"]=="scene-linear float32",r
        def add(mode):
            nodes=[{"id":"trimap","type":"input"}]
            inputs={"source":"__frame__","trimap":"trimap"};bindings={"trimap":trimap}
            if mode=="clean_plate_cutout":
                nodes.append({"id":"clean","type":"input"});inputs["background"]="clean";bindings["clean"]=clean
            nodes.append({"id":"recover","type":"closed_form_matte","inputs":inputs,
                "params":{"output":mode,"epsilon":EPS,"tolerance":TOL,"iterations":1024}})
            return c("add_vfx_graph",clip_id=source,graph={"nodes":nodes,"output":"recover"},clip_inputs=bindings,
                hide_inputs=True,fade=0)["effect_id"]
        render("source-render.exr");c("move_clip",clip_id=trimap,start=0)
        fx=add("matte");render("matte-render.exr");c("remove_effect",clip_id=source,effect_id=fx)
        c("move_clip",clip_id=clean,start=0);add("clean_plate_cutout")
        c("save_project",path=str(out/"cutout.kimo.json"));render("cutout-black.exr")
        t=time.perf_counter();c("export_alpha",path=str(out/"alpha-%05d.png"),format="png16",start=.5,end=13/24,audio=False)
        timings["alpha_png16"]=time.perf_counter()-t
        c("move_clip",clip_id=replacement,start=0);c("save_project",path=str(out/"recomposite.kimo.json"));render("recomposite.exr")
    for n in ("cutout.kimo.json","recomposite.kimo.json"):assert json.loads((out/n).read_text())["kimo"]["schema_version"]==14,n
    with np.load(out/"reference.npz") as q:
        src,tri,truth,dense,clean,new,fg=(q[n] for n in ("source","trimap","truth","dense","clean","replacement","fg"))
    tri=tri[:,:,3]
    src_actual=read_exr(out/"source-render.exr");matte=read_exr(out/"matte-render.exr")
    cut=read_exr(out/"cutout-black.exr");comp=read_exr(out/"recomposite.exr")
    for v in (src_actual,matte,cut,comp):assert np.all(v[:,:,3]==1)
    def maxerr(a,b):return float(np.max(np.abs(a.astype(np.float64)-b)))
    source_error=maxerr(src_actual,src);assert source_error<2e-6,source_error
    a=matte[:,:,0].astype(np.float64)
    assert np.array_equal(matte[:,:,0],matte[:,:,1]) and np.array_equal(matte[:,:,0],matte[:,:,2])
    assert np.all(a[tri==0]==0) and np.all(a[tri==1]==1) and np.all((a>=0)&(a<=1))
    dense_error=maxerr(a,dense);truth_error=maxerr(a,truth)
    assert dense_error<.005 and truth_error<.02,(dense_error,truth_error)
    # The working FLOAT timeline export is opaque black, so independently
    # verify the actual transparent straight-alpha image delivery in PNG16.
    png=list(out.glob("alpha-*.png"));assert len(png)==1,png
    raw=subprocess.run(["ffmpeg","-v","error","-i",str(png[0]),"-frames:v","1","-f","rawvideo",
         "-pix_fmt","rgba64le","-"],check=True,capture_output=True).stdout
    alpha16=np.frombuffer(raw,"<u2").reshape(H,W,4)[:,:,3].astype(np.float64)/65535
    alpha_error=maxerr(alpha16,a);assert alpha_error<2/65535+2e-6,alpha_error
    a=a[:,:,None];assoc=cut[:,:,:3].astype(np.float64)
    assert np.all(assoc[a[:,:,0]==0]==0) and assoc[:,:,0].max()>1 and assoc[:,:,2].min()<0
    clean_recomposed=assoc+(1-a)*clean[:,:,:3]
    clean_error=maxerr(clean_recomposed,src_actual[:,:,:3])
    nonzero=a[:,:,0]>0;zero=~nonzero
    clean_error_nonzero=maxerr(clean_recomposed[nonzero],src_actual[:,:,:3][nonzero])
    clean_error_zero=maxerr(clean_recomposed[zero],src_actual[:,:,:3][zero])
    zero_tolerance=1e-5*np.maximum(1,np.maximum(np.abs(clean[:,:,:3][zero]),np.abs(src_actual[:,:,:3][zero])))
    assert np.all(np.abs(clean_recomposed[zero]-src_actual[:,:,:3][zero]) <= zero_tolerance)
    new_error=maxerr(comp[:,:,:3],assoc+(1-a)*new[:,:,:3])
    fg_error=maxerr(assoc,a*fg)
    assert clean_error_nonzero<3e-6 and new_error<3e-6 and fg_error<.025,(clean_error_nonzero,new_error,fg_error)
    visual(out,src_actual,tri,a[:,:,0],comp)
    report={"binary":binary.name,"sdk_version":OpenEXR.__version__,"scope":prepared["scope"],"raster":[W,H],
      "pixel_checks_per_output":W*H,"prepared_sha256":sha(out/"prepared.json"),
      "dense_reference_math":prepared["dense_reference_math"],"exact_hard_foreground":prepared["hard_foreground"],
      "exact_hard_background":prepared["hard_background"],"source_max_abs_error":source_error,
      "matte_vs_dense_max_abs_error":dense_error,"matte_vs_dense_rms":float(np.sqrt(np.mean((a[:,:,0]-dense)**2))),
      "matte_vs_truth_max_abs_error":truth_error,"matte_vs_truth_rms":float(np.sqrt(np.mean((a[:,:,0]-truth)**2))),
      "png16_alpha_vs_matte_max_error":alpha_error,"associated_fg_signed_min":float(assoc.min()),
      "associated_fg_hdr_max":float(assoc.max()),"known_background_recomposition_max_abs_error":clean_error,
      "nonzero_alpha_recomposition_max_abs_error":clean_error_nonzero,"zero_alpha_recomposition_max_abs_error":clean_error_zero,
      "actual_new_background_max_abs_error":new_error,"associated_fg_vs_physical_truth_max_abs_error":fg_error,
      "render_seconds":timings,"file_sha256":{n:sha(out/n) for n in outputs if n!="proof.json"}|{png[0].name:sha(png[0])}}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps(report,indent=2))

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);s=p.add_subparsers(dest="mode",required=True)
    q=s.add_parser("prepare");q.add_argument("out",type=Path)
    q=s.add_parser("run");q.add_argument("binary",type=Path);q.add_argument("out",type=Path)
    a=p.parse_args()
    if a.mode=="prepare":prepare(a.out.resolve())
    else:run(a.binary.resolve(),a.out.resolve())

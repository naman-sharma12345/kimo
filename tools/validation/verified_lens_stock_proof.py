#!/usr/bin/env python3
"""Verified native lens pair and actual CC0 stock warps, all-pixel oracle.

Known calibrated-model coefficients are explicitly authored: this is not
a claim that the stock camera had this optical calibration. Two independent
warps demonstrate raw data interpolation and exact validity; image roundtrip
identity is neither expected nor asserted.
"""
import argparse,hashlib,json,os,shutil,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from planar_donor_stock_proof import W,H,FPS,SOURCE_SHA1,ffmpeg,encode,setup,sha

LENS={"focal_px":210.,"cx_px":157.2,"cy_px":88.3,"k1":-.18,"k2":.06,"p1":.014,"p2":-.009}
RADIUS=1.5
LIMIT=.001


def read_rgba(path,raw_map=False):
    with OpenEXR.File(str(path),separate_channels=True) as f:
        p=f.channels();hdr=f.header()
        a=np.stack([p[n].pixels for n in "RGBA"],axis=-1)
        assert a.shape==(H,W,4) and a.dtype==np.float32 and np.isfinite(a).all()
        if raw_map:
            assert set(p)==set("RGBA") and np.all(a[:,:,2].view(np.uint32)==0)
            assert np.all((a[:,:,3]==0)|(a[:,:,3]==1))
            for name in ("displayWindow","dataWindow"):
                assert np.array_equal(hdr[name][0],[0,0]) and np.array_equal(hdr[name][1],[W-1,H-1])
            assert hdr["pixelAspectRatio"]==1. and "chromaticities" not in hdr and "whiteLuminance" not in hdr
        return a


def forward(p):
    # Independent Brown-Conrady Cartesian polynomial in native pixel units.
    cx=np.array([LENS["cx_px"],LENS["cy_px"]])
    x,y=np.moveaxis((p-cx)/LENS["focal_px"],-1,0)
    u=x*x+y*y
    m=1+LENS["k1"]*u+LENS["k2"]*u*u
    a=x*m+2*LENS["p1"]*x*y+LENS["p2"]*(3*x*x+y*y)
    b=y*m+LENS["p1"]*(x*x+3*y*y)+2*LENS["p2"]*x*y
    return np.stack([a,b],axis=-1)*LENS["focal_px"]+cx


def inverse(q):
    # Independent vectorized central-finite-difference Jacobian, not the
    # engine's analytic Hessian or Newton line-search implementation.
    p=q.copy();e=1e-4
    for _ in range(30):
        residual=forward(p)-q
        if np.max(np.linalg.norm(residual,axis=-1))<1e-10:break
        jx=(forward(p+np.array([e,0.]))-forward(p-np.array([e,0.])))/(2*e)
        jy=(forward(p+np.array([0.,e]))-forward(p-np.array([0.,e])))/(2*e)
        det=jx[:,:,0]*jy[:,:,1]-jx[:,:,1]*jy[:,:,0];assert np.all(det>0)
        a=(jy[:,:,1]*residual[:,:,0]-jy[:,:,0]*residual[:,:,1])/det
        b=(-jx[:,:,1]*residual[:,:,0]+jx[:,:,0]*residual[:,:,1])/det
        p-=np.stack([a,b],axis=-1)
    assert np.max(np.linalg.norm(forward(p)-q,axis=-1))<1e-9
    return p


def consumer_position(m):
    xy=np.stack([m[:,:,0].astype(np.float64)*W,(1.-m[:,:,1].astype(np.float64))*H],axis=-1)
    center=np.rint(xy-.5)+.5
    cs=(center[:,:,0]/W).astype(np.float32);ct=(1-center[:,:,1]/H).astype(np.float32)
    xy[:,:,0]=np.where(cs==m[:,:,0],center[:,:,0],xy[:,:,0]);xy[:,:,1]=np.where(ct==m[:,:,1],center[:,:,1],xy[:,:,1])
    return xy


def supported(p):
    return (p[:,:,0]>=.5)&(p[:,:,0]<=W-.5)&(p[:,:,1]>=.5)&(p[:,:,1]<=H-.5)


def bilinear(src,xy,valid):
    # Integrate associated source radiance/coverage directly in f64.
    p=xy-.5
    x=p[:,:,0];y=p[:,:,1]
    x0=np.floor(x).astype(np.int64);y0=np.floor(y).astype(np.int64)
    u=x-x0;v=y-y0
    out=np.zeros((H,W,4),np.float64)
    for i,j,w in [(x0,y0,(1-u)*(1-v)),(x0+1,y0,u*(1-v)),(x0,y0+1,(1-u)*v),(x0+1,y0+1,u*v)]:
        take=valid&(w>0)
        assert np.all((i[take]>=0)&(i[take]<W)&(j[take]>=0)&(j[take]<H))
        out[take]+=src[j[take],i[take]].astype(np.float64)*w[take,None]
    return out


def panel(out,source,warps,maps,stats):
    def display(p):
        a=np.clip(p[:,:,:3],0,1);s=np.where(a<=.0031308,12.92*a,1.055*np.power(a,1/2.4)-.055)
        return Image.fromarray(np.uint8(np.rint(np.clip(s,0,1)*255)))
    im=Image.new("RGB",(1040,504),(14,21,31));d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=22);font=ImageFont.load_default(size=15);sub=ImageFont.load_default(size=16)
    d.text((16,12),"KIMO / Verified reversible lens coordinate pair on real stock",font=title,fill="#edf4fa")
    d.text((16,43),"Actual CC0 plate; explicitly authored Brown-Conrady lens, not the source camera's measured calibration.",font=font,fill="#b2c8db")
    for j,(name,a) in enumerate([("Original native plate",source),("Native undistort warp",warps["undistort"]),("Native redistort warp",warps["redistort"])]):
        x=16+j*340;d.text((x,76),name,font=sub,fill="#edf4fa");im.paste(display(a),(x,98))
    yy,xx=np.mgrid[:H,:W];p=np.stack([xx+.5,yy+.5],axis=-1)
    for j,name in enumerate(("undistort","redistort"),1):
        x=16+j*340;m=maps[name];coords=consumer_position(m);mag=np.linalg.norm(coords-p,axis=-1)
        a=np.clip(mag/40.,0,1)
        colors=np.stack([a,np.sqrt(a)*.8,1-a],axis=-1);colors[m[:,:,3]==0]=0
        pic=Image.fromarray(np.uint8(np.round(colors*255)))
        d.text((x,291),"Map displacement / black invalid",font=font,fill="#dce8f4");im.paste(pic,(x,313))
    d.text((16,296),"Actual full-pixel oracle",font=sub,fill="#edf4fa")
    for j,name in enumerate(("undistort","redistort")):
        y=327+j*66;s=stats[name]
        d.text((16,y),name.capitalize()+f": {s['valid_pixels']:,} valid",font=font,fill="#85dcc7")
        d.text((16,y+21),f"Coordinate error {s['max_coordinate_error_px']:.3g}px",font=font,fill="#d7e5ef")
        d.text((16,y+41),f"Native RGBA error {s['max_native_rgba_error']:.3g}",font=font,fill="#d7e5ef")
    im.save(out/"comparison.png")


def run(binary,source,out):
    assert hashlib.sha1(source.read_bytes()).hexdigest()==SOURCE_SHA1
    out.mkdir(parents=True,exist_ok=False)
    raw=ffmpeg(["-threads","1","-i",source,"-vf",f"scale={W}:{H}:flags=lanczos","-frames:v","1","-an","-f","rawvideo","-pix_fmt","rgb48le","pipe:1"])
    original=np.frombuffer(raw,dtype="<u2").reshape(H,W,3).copy()
    plate=out/"stock.mkv";encode(plate,[original])
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    pair=out/"pair";refusals={};frames={}
    def transparent(c,name):
        # Ordinary render_float_exr starts on opaque black by design.
        # The production full-float sequence path starts truly transparent
        # and preserves associated samples, including the invalid STMap alpha.
        dest=out/name
        reply=c("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=0,frame_count=1,alpha_mode="associated")
        assert reply["transparent_canvas"] and reply["alpha_mode"]=="associated"
        assert sha(dest/"manifest.json")==reply["manifest_sha256"]
        record=json.loads((dest/"manifest.json").read_text())["frames"][0]
        path=dest/record["file"];assert sha(path)==record["sha256"]
        frames[name]=path
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip=setup(c,plate,1)
        transparent(c,"source")
        req=dict(dest_dir=str(pair),width=W,height=H,lens=LENS,certified_radius=RADIUS,max_roundtrip_px=LIMIT)
        exported=c("export_verified_lens_stmap_pair",**req)
        verified=c("verify_lens_stmap_pair",directory=str(pair),expect_manifest_sha256=exported["manifest_sha256"])
        assert verified["exact_raw_st_words"]
        c("attach_st_map",clip_id=clip,path=str(pair/"undistort.exr"),validity_channel="A",filter="bilinear")
        transparent(c,"undistort-warp")
        def reject(name,tool,needle,**args):
            try:c(tool,**args)
            except KimoError as e:
                assert needle in str(e),(name,str(e));refusals[name]=str(e)
            else:raise AssertionError(name)
        reject("occupied_bundle","export_verified_lens_stmap_pair","already exists",**req)
        reject("folded_profile","export_verified_lens_stmap_pair","Jacobian",**dict(req,dest_dir=str(out/"folded"),lens=dict(LENS,k1=-1.,k2=0.)))
        reject("manifest_digest","verify_lens_stmap_pair","SHA256",directory=str(pair),expect_manifest_sha256="0"*64)
        reject("insufficient_domain","export_verified_lens_stmap_pair","canvas",**dict(req,dest_dir=str(out/"small-domain"),certified_radius=.1))
        assert not (out/"folded").exists() and not (out/"small-domain").exists()
        # A copied bundle is valid. Same-length map byte tampering must be
        # caught by the original digest before the modified EXR is interpreted.
        copy=out/"copied-pair";shutil.copytree(pair,copy)
        assert c("verify_lens_stmap_pair",directory=str(copy),expect_manifest_sha256=exported["manifest_sha256"])["exact_raw_st_words"]
        victim=copy/"redistort.exr";data=bytearray(victim.read_bytes());data[-1]^=1;victim.write_bytes(data)
        reject("altered_map_bytes","verify_lens_stmap_pair","original bytes differ",directory=str(copy),expect_manifest_sha256=exported["manifest_sha256"])
        assert sha(pair/"redistort.exr")==exported["verified_pair"]["redistort"]["sha256"]
    with Kimo(exe=str(binary),timeout=120) as k:
        clip=setup(k.call,plate,1);k.call("attach_st_map",clip_id=clip,path=str(pair/"redistort.exr"),validity_channel="A",filter="bilinear")
        transparent(k.call,"redistort-warp")
    src=read_rgba(frames["source"]);assert np.all(src[:,:,3]==1)
    yy,xx=np.mgrid[:H,:W];p=np.stack([xx+.5,yy+.5],axis=-1)
    maps={};warps={};stats={}
    for name in ("undistort","redistort"):
        m=maps[name]=read_rgba(pair/f"{name}.exr",True);f=warps[name]=read_rgba(frames[f"{name}-warp"])
        expected=forward(p) if name=="undistort" else inverse(p)
        raw=np.stack([m[:,:,0].astype(np.float64)*W,(1-m[:,:,1].astype(np.float64))*H],axis=-1)
        max_coord=float(np.max(np.linalg.norm(raw-expected,axis=-1)));assert max_coord<.00005,(name,max_coord)
        xy=consumer_position(m);valid=supported(expected)&supported(xy)
        assert np.array_equal(valid,m[:,:,3]==1),(name,"validity")
        # Invalid S/T can be outside the inverse-certified output canvas.
        # Avoid asking the independent inverse solver to invert those cells.
        vxy=np.where(valid[:,:,None],xy,p)
        back=inverse(vxy) if name=="undistort" else forward(vxy)
        max_back=float(np.max(np.linalg.norm(back[valid]-p[valid],axis=-1)));assert max_back<LIMIT,(name,max_back)
        truth=bilinear(src,xy,valid);err=float(np.max(np.abs(f.astype(np.float64)-truth)));assert err<3e-6,(name,err)
        assert np.all(f[~valid]==0) and np.all(f[valid,3]==1)
        record=exported["verified_pair"][name];assert record["measure"]["valid_pixels"]==int(valid.sum())
        assert sha(pair/f"{name}.exr")==record["sha256"]
        stats[name]={"valid_pixels":int(valid.sum()),"invalid_pixels":int((~valid).sum()),"max_coordinate_error_px":max_coord,
            "max_independent_roundtrip_px":max_back,"max_native_rgba_error":err,"actual_map_sha256":record["sha256"]}
    panel(out,src,warps,maps,stats)
    proof={"binary_sha256":sha(binary),"original_sha1":SOURCE_SHA1,"original_sha256":sha(source),"controlled_stock_sha256":sha(plate),
        "source_page":"https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm","author":"bellergy","license":"CC0 1.0",
        "scope":"Real stock texture warped with deliberately authored calibration, not measured source lens. Independent raw coordinate and full native render oracle; no image roundtrip identity claim.",
        "export":exported,"verify":verified,"actual":stats,"refusals":refusals,
        "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps(proof,indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("source",type=Path);a.add_argument("out",type=Path);p=a.parse_args()
    run(p.binary.resolve(),p.source.resolve(),p.out.resolve())

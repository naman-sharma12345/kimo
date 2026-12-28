"""Independent native-managed VFR production proof, including signed source excursions.

Uses actual CC0 stock with original VFR PTS and independently authored raw
8-bit left-sited chroma/foot/headroom test imagery. Native YUV bytes and clock,
analytically reconstructed color, SDK FLOAT32 EXRs, exact edit persistence and
source/color refusal invariance are checked, never inferred from display PNGs.
"""
import argparse
from bisect import bisect_right
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess

import numpy as np
import OpenEXR as exr
from PIL import Image, ImageDraw
from verified_vfr_stock import Kimo, KimoError, author, file_sha, hashes, show

RATE=Fraction(24000,1001)
START,LENGTH=4,20
REC709=np.array([[.64,.33],[.30,.60],[.15,.06],[.3127,.3290]],dtype=np.float64)
ACESCG=np.array([[.713,.293],[.165,.830],[.128,.044],[.32168,.33767]],dtype=np.float64)
BRADFORD=np.array([[.8951,.2664,-.1614],[-.7502,1.7135,.0367],[.0389,-.0685,1.0296]])

def sec(i):
    return float(Fraction(i)/RATE)

def raw(path,pix):
    return subprocess.check_output(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(path),
        "-map","0:v:0","-an","-sn","-dn","-filter_threads","1","-threads:v","1","-pix_fmt",pix,
        "-fps_mode","passthrough","-f","rawvideo","-"])

def make_synthetic(path,w,h,location="left",tag="bt709"):
    """Actual authored planar YUV codes. Codec losslessness checked separately."""
    y,x=np.indices((h,w));cy,cx=np.indices((h//2,w//2))
    planes=[]
    for i in range(30):
        yy=((9*x+13*y+17*i)%256).astype(np.uint8)
        # abrupt chroma edges/impulses, exact integer sample centers and corners
        cb=((71*cx+91*cy+23*i)%256).astype(np.uint8)
        cr=((211-57*cx+39*cy+37*i)%256).astype(np.uint8)
        cb[0,0]=0;cr[-1,-1]=255
        planes.append(b"".join(a.tobytes() for a in (yy,cb,cr)))
    params=f"colorprim={tag}:transfer={tag}:colormatrix={tag}"
    if location=="center":params+=":chromaloc=1"
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt","yuv420p",
        "-s",f"{w}x{h}","-r","25","-color_range","tv","-colorspace",tag,"-color_primaries",tag,"-color_trc",tag,
        "-chroma_sample_location",location,"-i","-","-vf","select=not(eq(n\\,4)+eq(n\\,12)),setsar=1",
        "-filter_threads","1","-an","-c:v","libx264","-qp","0","-g","1","-bf","0","-pix_fmt","yuv420p",
        "-threads:v","1","-x264-params",params,"-color_range","tv","-colorspace",tag,
        "-color_primaries",tag,"-color_trc",tag,"-chroma_sample_location",location,
        "-enc_time_base","1:1000","-video_track_timescale","1000","-fps_mode","passthrough","-f","mp4","-n",str(path)],
        input=b"".join(planes),check=True)
    want=b"".join(x for i,x in enumerate(planes) if i not in (4,12))
    assert raw(path,"yuv420p")==want
    return want

def matrix(src,dst):
    def xyz(xy):return np.array([xy[0]/xy[1],1.,(1-xy[0]-xy[1])/xy[1]],dtype=np.float64)
    def rgb_xyz(c):
        a=np.stack([xyz(x) for x in c[:3]],axis=1)
        return a @ np.diag(np.linalg.solve(a,xyz(c[3])))
    src_white=BRADFORD @ xyz(src[3]);dst_white=BRADFORD @ xyz(dst[3])
    adapt=np.linalg.solve(BRADFORD,np.diag(dst_white/src_white) @ BRADFORD)
    return np.linalg.solve(rgb_xyz(dst),adapt @ rgb_xyz(src))

WORK=matrix(REC709,ACESCG)
assert np.max(np.abs(WORK @ np.ones(3)-np.ones(3)))<1e-12

def lanczos(coords,n):
    # Independent analytic normalized support, not engine's precomputed constants.
    taps=np.floor(coords).astype(np.int64)[:,None]+np.arange(-2,4)
    d=coords[:,None]-taps
    values=np.where(abs(d)<3,np.sinc(d)*np.sinc(d/3),0.)
    values/=values.sum(axis=1,keepdims=True)
    return np.clip(taps,0,n-1),values

def rec709_native(b,w,h):
    words=np.frombuffer(b,dtype=np.uint8)
    n=w*h;assert len(words)==n*3//2
    xi,xw=lanczos(np.arange(w,dtype=np.float64)/2,w//2)
    yi,yw=lanczos((np.arange(h,dtype=np.float64)-.5)/2,h//2)
    def lift(p):
        v=(p.astype(np.float64).reshape(h//2,w//2)-128)/224
        horizontal=np.einsum("hxt,xt->hx",v[:,xi],xw,optimize=False)
        return np.einsum("ytx,yt->yx",horizontal[yi,:],yw,optimize=False)
    y=(words[:n].astype(np.float64).reshape(h,w)-16)/219
    u=lift(words[n:n+n//4]);v=lift(words[n+n//4:])
    r=y+1.5748*v;b=y+1.8556*u
    # Derive green from luma relation, independent of production expansion.
    g=(y-.2126*r-.0722*b)/.7152
    rgb=np.stack([r,g,b],axis=-1)
    return np.where(abs(rgb)<.081,rgb/4.5,np.sign(rgb)*((abs(rgb)+.099)/1.099)**(1/.45))

def expected(rec,gamut):
    rgb=rec if gamut==0 else rec @ WORK.T
    return np.concatenate((rgb,np.ones((*rgb.shape[:2],1))),axis=2).astype(np.float32)

def inspect(path,gamut,w,h,record=None):
    chroma=REC709 if gamut==0 else ACESCG
    with exr.File(str(path),separate_channels=True) as f:
        c=f.channels();head=f.header()
        assert set(c)==set("RGBA") and all(v.pixels.dtype==np.float32 for v in c.values())
        np.testing.assert_allclose(head["chromaticities"],chroma.reshape(-1),atol=1e-6,rtol=0.)
        assert head["whiteLuminance"]==100. and head["pixelAspectRatio"]==1.
        if record is not None:
            assert head["kimoTimelineFrame"]==record and head["kimoAlphaMode"]=="straight",head
            assert head["kimoProjectFps"]==float(RATE)
            assert abs(head["kimoTimelineSeconds"]-sec(record))<=2*np.spacing(sec(record))
        a=np.stack([c[k].pixels.copy() for k in "RGBA"],axis=-1)
    assert a.shape==(h,w,4) and a.dtype==np.float32 and np.isfinite(a).all()
    assert np.all(a[:,:,3]==1.)
    return a

def compare(got,want):
    assert got.shape==want.shape
    err=float(np.max(abs(got.astype(np.float64)-want)))
    assert err<1e-6,("actual FLOAT32 source color mismatch",err)
    return err

def settings(gamut):
    return dict(enabled=True,linear_resample=True,input_gamut=0,input_transfer=8,
                working_gamut=gamut,output_gamut=0,output_transfer=1,
                reference_white=100,tone_map=False,gamut_compress=False)

def refuse(k,n,edit=False,**a):
    before=k.call("get_project") if edit else None
    try:k.call(n,**a)
    except KimoError as e:
        if edit:assert k.call("get_project")==before,(n,"mutated")
        return str(e)
    raise AssertionError((n,"unexpected success"))

def append_padding(p):
    with p.open("ab") as f:f.write(struct.pack(">I4s4s",12,b"free",b"w28!"))

def inventory(src,w,h):
    native=raw(src,"yuv420p");n=w*h*3//2;assert len(native)%n==0
    rows=hashes(src);pts=[a[0] for a in rows]
    assert len(rows)==len(native)//n
    for i,(pt,size,digest) in enumerate(rows):
        assert size==n and hashlib.sha256(native[i*n:(i+1)*n]).hexdigest()==digest
    f=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_entries","frame=pts,best_effort_timestamp","-of","json",str(src)]))["frames"]
    assert len(f)==len(pts) and all(x.get("pts")==x.get("best_effort_timestamp")==pts[i] for i,x in enumerate(f))
    return native,rows,pts

def run_sequence(k,out,gamut,w,h,clock,rec,keep=None):
    result=k.call("export_scene_linear_exr_sequence",dest_dir=str(out),start_frame=START,frame_count=LENGTH,alpha_mode="straight")
    manifest=out/"manifest.json";assert file_sha(manifest)==result["manifest_sha256"]
    m=json.loads(manifest.read_text())
    assert (m["start_frame"],m["frame_count"],m["end_frame_exclusive"],m["working_gamut"],m["sample_type"],m["alpha_mode"],m["fps"])==(START,LENGTH,START+LENGTH,gamut,"FLOAT32","straight",float(RATE))
    assert m["output_transform_applied"] is False and m["working_domain"]=="scene_linear"
    report={"frame_count":LENGTH,"complete_float32_bytes":0,"negative_channels":0,"overunity_channels":0,"min":0.,"max":0.,"max_abs_error":0.,"rgba_sha256_by_record":[],"manifest_sha256":result["manifest_sha256"]}
    for i,(row,r) in enumerate(zip(clock,m["frames"])):
        ordinal=row["native_ordinal"];rf=START+i;p=out/r["file"];assert r["frame"]==rf and file_sha(p)==r["sha256"]
        got=inspect(p,gamut,w,h,rf);want=expected(rec[ordinal],gamut)
        err=compare(got,want);digest=hashlib.sha256(got.tobytes()).hexdigest()
        report["max_abs_error"]=max(report["max_abs_error"],err)
        report["negative_channels"]+=int(np.count_nonzero(got[:,:,:3]<0))
        report["overunity_channels"]+=int(np.count_nonzero(got[:,:,:3]>1))
        report["min"]=min(report["min"],float(got[:,:,:3].min()))
        report["max"]=max(report["max"],float(got[:,:,:3].max()))
        report["complete_float32_bytes"]+=got.nbytes
        report["rgba_sha256_by_record"].append(digest)
        if keep is not None:assert digest==keep["rgba_sha256_by_record"][i],("split/reload changed FLOAT32",rf)
    return report

def source_proof(engine,folder,src,w,h,in_ms,pts_expected,end_tick,do_negative):
    folder.mkdir();native,rows,pts=inventory(src,w,h);assert pts==pts_expected
    n=w*h*3//2;rec=[rec709_native(native[i*n:(i+1)*n],w,h) for i in range(len(pts))]
    clock=[]
    for i in range(LENGTH):
        tick=Fraction(in_ms)+Fraction(i)/RATE*1000;j=bisect_right(pts,tick)-1
        assert 0<=j<len(pts) and tick<end_tick
        clock.append({"record":START+i,"native_tick":str(tick),"native_ordinal":j,"native_pts":pts[j],
                      "native_interval_end":pts[j+1] if j+1<len(pts) else end_tick})
    original=src.read_bytes();source_sha=file_sha(src);refusals={};outputs={}
    with Kimo(engine) as k:
        k.call("new_project",width=w,height=h,fps=float(RATE),render_quality="current")
        aid=k.call("import_media",path=str(src))["asset_id"];tr=k.call("add_track")["track_id"]
        clip=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START),duration=sec(LENGTH),in_point=in_ms/1000)["clip_id"]
        if do_negative:
            proxy=folder/"registered-native-vfr-proxy.mp4"
            q=k.call("proxy_generate_verified_vfr",asset_id=aid,path=str(proxy))["proxy"]
            assert q["verified_vfr"]["native_yuv420p_frame_sha256"]==[r[2] for r in rows]
            k.call("proxy_set_enabled",enabled=True)
            proxy.rename(folder/"retired-proxy-preserved.mp4")
        k.call("set_color_pipeline",settings=settings(0))
        result=k.call("set_original_vfr_conform",asset_id=aid,enabled=True)
        assert result["original_sha256"]==source_sha and result["native_frames"]==len(rows) and result["exclusive_end_tick"]==end_tick
        assert result["working_color"]["unsigned_rgb_intermediate"] is False and result["working_color"]["source_excursions_clamped"] is False
        outputs["rec709"]=run_sequence(k,folder/"rec709-sequence",0,w,h,clock,rec)
        assert outputs["rec709"]["overunity_channels"]>0
        k.call("set_color_pipeline",settings=settings(3))
        outputs["acescg"]=run_sequence(k,folder/"acescg-sequence",3,w,h,clock,rec)
        # Direct staged stills are the ordinary renderer, not an independent plate decoder.
        keep=folder/"native-working.exr";rf=START+9
        k.call("render_float_exr",time=sec(rf),path=str(keep))
        got=inspect(keep,3,w,h);want=expected(rec[clock[9]["native_ordinal"]],3)
        outputs["direct_exr"]={"bytes":got.nbytes,"max_abs_error":compare(got,want),"sha256":file_sha(keep)}
        if do_negative:
            import tifffile
            tiff=folder/"native-working.tiff";k.call("render_float_tiff",time=sec(rf),path=str(tiff))
            got_tiff=tifffile.imread(tiff);assert got_tiff.dtype==np.float32
            outputs["direct_tiff"]={"bytes":got_tiff.nbytes,"max_abs_error":compare(got_tiff,want),"sha256":file_sha(tiff)}
        right=k.call("split_clip",clip_id=clip,at=sec(START+7))["right_clip_id"]
        saved=folder/"managed-split.kimo";k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text());assert doc["kimo"]["schema_version"]==26
        binding=doc["editorial"]["original_vfr"][aid]
        assert binding["presentation_ticks"]==pts and binding["native_yuv420p_frame_sha256"]==[r[2] for r in rows]
        k.call("load_project",path=str(saved))
        outputs["split_reopen_acescg"]=run_sequence(k,folder/"split-reopen-acescg",3,w,h,clock,rec,outputs["acescg"])
        if do_negative:
            for key,bad in [("linear_resample",False),("input_transfer",1),("input_gamut",1),("working_gamut",1),("tone_map",True),("gamut_compress",True),("output_transfer",6)]:
                q=settings(3);q[key]=bad;refusals[key]=refuse(k,"set_color_pipeline",edit=True,settings=q)
            refusals["clip_override"]=refuse(k,"set_clip_input_color",edit=True,clip_id=right,gamut=0,transfer=8)
            refusals["record_interp"]=refuse(k,"project_set",edit=True,frame_blend_conform=True)
            refusals["legacy_render_quality"]=refuse(k,"project_set",edit=True,render_quality="legacy")
            refusals["retime"]=refuse(k,"set_speed",edit=True,clip_id=right,speed=2)
            refusals["non_lattice"]=refuse(k,"trim_clip",edit=True,clip_id=right,in_point=.13745)
            old=dict(doc);old["kimo"]=dict(doc["kimo"]);old["kimo"]["schema_version"]=25
            oldfile=folder/"old-schema.kimo";oldfile.write_text(json.dumps(old))
            refusals["old_schema"]=refuse(k,"load_project",path=str(oldfile))
            # Plausible, structurally valid map forgery must fail actual native proof.
            bad=json.loads(saved.read_text());bad["editorial"]["original_vfr"][aid]["presentation_ticks"][12]+=1
            forged=folder/"forged.kimo";forged.write_text(json.dumps(bad));k.call("load_project",path=str(forged))
            keep_sha=file_sha(keep);tiff_sha=file_sha(tiff)
            refusals["forged_map"]=refuse(k,"render_float_exr",time=sec(rf),path=str(keep))
            assert file_sha(keep)==keep_sha
            k.call("load_project",path=str(saved))
            mt=src.stat().st_mtime_ns
            try:
                changed=bytearray(original);changed[-1]^=1;src.write_bytes(changed)
                os.utime(src,ns=(src.stat().st_atime_ns,mt));assert src.stat().st_mtime_ns==mt
                refusals["same_stat_exr"]=refuse(k,"render_float_exr",time=sec(rf),path=str(keep))
                refusals["same_stat_tiff"]=refuse(k,"render_float_tiff",time=sec(rf),path=str(tiff))
                faildir=folder/"stale-unpublished-sequence"
                refusals["same_stat_sequence"]=refuse(k,"export_scene_linear_exr_sequence",dest_dir=str(faildir),start_frame=START,frame_count=LENGTH,alpha_mode="straight")
                assert not faildir.exists() and file_sha(keep)==keep_sha and file_sha(tiff)==tiff_sha
            finally:
                src.write_bytes(original);os.utime(src,ns=(src.stat().st_atime_ns,mt))
        # Switch off managed color, explicitly retain W27 timing and old
        # native display conversion. Actual original byte-exact PNG route.
        k.call("set_color_pipeline",settings={"enabled":False})
        w27=raw(src,"rgba");ord0=clock[9]["native_ordinal"];pix=w*h*4
        old=folder/"explicit-unmanaged-return.png"
        r=k.call("render_frame",time=sec(rf),path=str(old),inline="never")
        assert r["proxy_assets"]==[] and Image.open(old).convert("RGBA").tobytes()==w27[ord0*pix:(ord0+1)*pix]
    assert file_sha(src)==source_sha
    return {"original_sha256":source_sha,"native_source_frames":len(rows),"native_YUV_bytes":len(native),
            "source_pts_ms":pts,"exclusive_source_tick":end_tick,"record_clock":clock,
            "all_explicit_native_pts_equal_decoded_best_effort":True,"outputs":outputs,"refusals":refusals}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);engine=str(a.engine.resolve());stock=a.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    stock_sha=file_sha(stock);original=out/"reviewed-real-stock.mp4";author(stock,original);append_padding(original)
    pts=[x["best_effort_timestamp"] for x in show(stock)["frames"][:24]]
    assert pts[11:13]==[440,520]
    real=source_proof(engine,out/"real",original,320,180,137,pts,1000,True)
    synthetic=out/"authored-native-chroma.mp4";expected_raw=make_synthetic(synthetic,96,64);append_padding(synthetic)
    assert raw(synthetic,"yuv420p")==expected_raw
    synth=source_proof(engine,out/"synthetic",synthetic,96,64,123,[i*40 for i in range(30) if i not in (4,12)],1200,False)
    assert synth["outputs"]["rec709"]["negative_channels"]>0 and synth["outputs"]["rec709"]["overunity_channels"]>0
    assert synth["outputs"]["acescg"]["negative_channels"]>0 and synth["outputs"]["acescg"]["overunity_channels"]>0
    # Genuine incompatible source siting encoded with H.264 center VUI.
    wrong=out/"explicit-center-chroma.mp4";make_synthetic(wrong,96,64,location="center")
    info=show(wrong);assert info["streams"][0]["chroma_location"]=="center"
    with Kimo(engine) as k:
        k.call("new_project",width=96,height=64,fps=float(RATE),render_quality="current")
        k.call("set_color_pipeline",settings=settings(3))
        aid=k.call("import_media",path=str(wrong))["asset_id"]
        wrong_chroma=refuse(k,"set_original_vfr_conform",edit=True,asset_id=aid,enabled=True)
    # Actual EXR results display-only: ordinary exposure-encoded view plus
    # exact measured overunity false-color overlay (not synthetic new detail).
    panel=Image.new("RGB",(4*320,245),(22,27,34));draw=ImageDraw.Draw(panel)
    for i,j in enumerate((7,8,9,10)):
        row=real["record_clock"][j];rf=START+j
        pic=inspect(out/"real"/"rec709-sequence"/f"frame_{rf:08d}.exr",0,320,180,rf)
        rgb=pic[:,:,:3];gamma=np.where(rgb<=.0031308,12.92*rgb,1.055*(np.maximum(rgb,0)**(1/2.4))-.055)
        visible=(np.clip(gamma,0,1)*255+.5).astype(np.uint8)
        hot=np.any(rgb>1,axis=2)
        visible[hot]=[255,177,36]
        x=i*320;panel.paste(Image.fromarray(visible),(x,0))
        draw.text((x+6,184),f"Record {rf} | native PTS {row['native_pts']} ms",fill="white")
        draw.text((x+6,201),f"Preserved RGB >1: {int(np.count_nonzero(rgb>1))} channels",fill=(255,207,115))
        draw.text((x+6,219),"Amber = preserved source excursion (view only)",fill="white")
    panel_path=out/"native-managed-vfr-real-stock-panel.png";panel.save(panel_path)
    result={"engine_sha256":file_sha(Path(engine)),"openexr_sdk":exr.__version__,"stock_sha256":stock_sha,
            "actual_managed_real_stock":real,"actual_managed_synthetic_chroma":synth,"wrong_native_chroma_refusal":wrong_chroma,
            "display_only_panel_sha256":file_sha(panel_path),
            "scope":"source-reviewed limited BT709 progressive left-sited native YUV420P; explicit normalized Lanczos3, signed inverse BT709 and working Rec709/ACEScg, no unsigned intermediary or output transform in native FLOAT EXR; plain native-size exact VFR timeline only, no HDR capture claims"}
    assert file_sha(stock)==stock_sha
    (out/"proof.json").write_text(json.dumps(result,indent=2));print(json.dumps(result,indent=2))

if __name__=="__main__":main()

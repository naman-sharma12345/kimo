"""Verify mixed-raster native VFR aperture conform through the official OpenEXR SDK.

Both CC0 plates are explicitly authored, tagged derivatives of 8-bit inputs.
Native presentation clocks, original decoded words, source-vs-record geometry,
area overlaps, reconstruction, grade and crop are independently checked.
No claim of HDR camera capture, lens estimation or generalized upscaling.
"""
import argparse
from copy import deepcopy
from fractions import Fraction
from functools import lru_cache
import json
import math
import os
from pathlib import Path
import subprocess

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw

from managed_native_scene_hlg import (
    HLG, P420, P422, PTS, STOCK_SHA, clock, cut_project, digest, encode,
    make_authored, make_synthetic, scene_oracle, stock_planes, synth, native, probe,
)
from managed_native_vfr_stock import ACESCG, REC709, RATE, START, append_padding, expected, matrix, rec709_native, sec, settings
from managed_vfr_creative_stock import checked_refusal, pixels, prop
from verified_vfr_stock import Kimo, file_sha

MT_SHA="594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6"
CANVAS=[128,80]
COUNT=5
SPEED=Fraction(1000,1001)
GRADE={"exposure":.25,"gain_r":1.04,"gain_g":.995,"gain_b":.95,
       "offset":-.00625,"contrast":1.,"saturation":1.}


def spec(src,dst,filter="pixel_area"):
    return dict(canvas=CANVAS,source_rect=src,destination_rect=dst,filter=filter)


def sdr_stock(stock, out):
    w,h=144,90
    filt=f"crop=1152:720:16:0,scale={w}:{h}:flags=lanczos:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,format=yuv420p,setsar=1"
    raw=subprocess.check_output(["ffmpeg","-v","error","-threads","1","-i",str(stock),
        "-an","-vf",filt,"-frames:v","30","-filter_threads","1","-pix_fmt","yuv420p",
        "-threads:v","1","-f","rawvideo","-"])
    n=w*h*3//2;assert len(raw)==30*n
    tags=["-color_range","tv","-colorspace","bt709","-color_primaries","bt709",
          "-color_trc","bt709","-chroma_sample_location","left"]
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt","yuv420p",
        "-s",f"{w}x{h}","-r","25",*tags,"-i","-","-vf",r"select=not(eq(n\,4)+eq(n\,12)),setsar=1",
        "-filter_threads","1","-an","-c:v","libx264","-qp","0","-g","1","-bf","0",
        "-threads:v","1","-pix_fmt","yuv420p","-x264-params",
        "colorprim=bt709:transfer=bt709:colormatrix=bt709",*tags,
        "-enc_time_base","1:1000","-video_track_timescale","1000",
        "-fps_mode","passthrough","-n",str(out)],input=raw,check=True)
    append_padding(out)
    q=probe(out)
    assert len(q["streams"])==1
    for f in [q["streams"][0],*q["frames"]]:
        assert [f[k] for k in ("width","height","pix_fmt","color_range","color_space",
              "color_primaries","color_transfer","chroma_location","sample_aspect_ratio")]==[w,h,"yuv420p","tv","bt709","bt709","bt709","left","1:1"]
    assert [f["pts"] for f in q["frames"]]==PTS and q["streams"][0]["duration_ts"]==1200
    want=[raw[i*n:(i+1)*n] for i in range(30) if i not in (4,12)]
    assert native(out,"yuv420p")==b"".join(want)
    return want


@lru_cache(maxsize=32)
def weights_area(s,d):
    """Independent exact rational cell overlaps; stores a dense small oracle matrix."""
    rows=[]
    for j in range(d):
        lo,hi=Fraction(j*s,d),Fraction((j+1)*s,d)
        span=hi-lo
        vals=[max(Fraction(0),min(hi,i+1)-max(lo,i))/span for i in range(s)]
        assert sum(vals)==1
        rows.append(vals)
    return np.asarray(rows,np.float64)


@lru_cache(maxsize=32)
def weights_reconstruct(s,d):
    # Analytic sinc evaluated by numpy instead of engine's sin implementation;
    # dense clamped-aperture matrix explicitly sums repeated boundary taps.
    rows=[]
    for j in range(d):
        center=Fraction((2*j+1)*s,2*d)-Fraction(1,2)
        indices=np.arange(-3,s+3)
        delta=float(center)-indices
        v=np.where(np.abs(delta)<3,np.sinc(delta)*np.sinc(delta/3),0.)
        v/=v.sum()
        row=np.zeros(s)
        for i,w in zip(indices,v,strict=True):
            row[np.clip(i,0,s-1)]+=w
        rows.append(row)
    return np.asarray(rows)


def spatial(src,profile):
    sw,sh=profile["source_rect"][2:]
    sx,sy=profile["source_rect"][:2]
    tx,ty,dw,dh=profile["destination_rect"]
    crop=src[sy:sy+sh,sx:sx+sw,:3]
    if profile["filter"]=="pixel_area":
        qx,qy=weights_area(sw,dw),weights_area(sh,dh)
    else:
        qx,qy=weights_reconstruct(sw,dw),weights_reconstruct(sh,dh)
    # Independent dense matrix contraction, double before the one F32 store.
    x=np.array(qx,dtype=np.float64);y=np.array(qy,dtype=np.float64)
    rgb=np.einsum("by,yxc,ax->bac",y,crop.astype(np.float64),x,optimize=True)
    if profile["filter"]=="pixel_area":
        footprint=Fraction(sw*sh,dw*dh)
        np.testing.assert_allclose(rgb.sum(axis=(0,1))*float(footprint),
            crop.astype(np.float64).sum(axis=(0,1)),rtol=2e-12,atol=1e-8)
    out=np.zeros((CANVAS[1],CANVAS[0],4),np.float32)
    out[ty:ty+dh,tx:tx+dw,:3]=rgb.astype(np.float32)
    out[ty:ty+dh,tx:tx+dw,3]=1
    return out


def creative(src,dx,dy,opacity,mode):
    out=np.zeros_like(src);h,w,_=src.shape
    sx,sy=max(0,-dx),max(0,-dy)
    tx,ty=max(0,dx),max(0,dy)
    nw,nh=w-abs(dx),h-abs(dy)
    a=src[sy:sy+nh,sx:sx+nw]
    mask=a[...,3]>0
    rgb=(a[...,:3].astype(np.float64)*(2.**GRADE["exposure"])
         *np.array([GRADE["gain_"+c] for c in "rgb"])+GRADE["offset"]).astype(np.float32)
    rgb=np.where(mask[...,None],rgb,0)
    alpha=np.float32(opacity)*a[...,3]
    rgb=rgb*alpha[...,None]
    if mode=="straight":
        rgb=np.where(mask[...,None],(rgb.astype(np.float64)/float(np.float32(opacity))).astype(np.float32),0)
    out[ty:ty+nh,tx:tx+nw,:3]=rgb
    out[ty:ty+nh,tx:tx+nw,3]=alpha
    return out


def check(got,want,label):
    assert got.shape==want.shape and got.dtype==want.dtype==np.float32 and np.isfinite(got).all(),label
    assert np.array_equal(got[...,3],want[...,3]),(label,"hard aperture coverage mismatch")
    blank=want[...,3]==0
    assert np.array_equal(got[blank],want[blank]),(label,"RGB leakage outside aperture")
    err=np.abs(got.astype(np.float64)-want)
    # Different order of double contractions and a separate F32 grading
    # boundary: absolute epsilon for cancellation at zero plus 3 ULPs.
    tolerance=3*np.abs(np.spacing(want)).astype(np.float64)+2.e-6
    assert (err<=tolerance).all(),(label,float(err.max()),int(np.count_nonzero(err>tolerance)))
    return dict(rgba_bytes=got.nbytes,unequal_words=int(np.count_nonzero(got!=want)),
        max_error=float(err.max()),transparent_pixels=int(blank.sum()),negative_rgb=int((got[..., :3]<0).sum()),
        overunity_rgb=int((got[...,:3]>1).sum()),rgba_sha256=digest(got.tobytes()))


def remux_variant(raw,w,h,profile):
    sx,sy,sw,sh=profile["source_rect"]
    for frame in raw:
        words=np.frombuffer(frame,"<u2").copy()
        y=words[:w*h].reshape(h,w)
        outside=np.ones((h,w),bool);outside[sy:sy+sh,sx:sx+sw]=False
        y[outside]^=1023
        yield words.tobytes()


def create_fixtures(out, speedboat, mount):
    sources=[]
    p=out/"mount-sdr-144x90.mp4";raw=sdr_stock(mount,p)
    sources.append((p,"yuv420p",144,90,raw,False,spec([6,8,132,72],[9,10,110,60])))
    p=out/"speedboat-scene-hlg-192x108.mp4"
    raw=encode(p,P420,192,108,stock_planes(speedboat,192,108))
    sources.append((p,P420,192,108,raw,True,spec([5,3,180,100],[4,8,108,60])))
    profile=spec([3,2,36,24],[10,4,108,72],"lanczos3_magnify")
    authored=list(synth(P422,48,32))
    p=out/"magnification-hlg-48x32.mp4";raw=encode(p,P422,48,32,authored)
    sources.append((p,P422,48,32,raw,True,profile))
    v=out/"magnification-outside-luma-variant.mp4"
    changed=encode(v,P422,48,32,remux_variant(authored,48,32,profile))
    assert all(x!=y for x,y in zip(raw,changed,strict=True))
    sources.append((v,P422,48,32,changed,True,profile))
    return sources


def frame_oracle(src,ordinal,gamut):
    _,pf,w,h,raw,is_hlg,profile=src
    f=scene_oracle(raw[ordinal],pf,w,h,gamut) if is_hlg else expected(rec709_native(raw[ordinal],w,h),gamut)
    return spatial(f,profile)


def export(k,folder,gamut,sources,mode,edited=False):
    ords,queries=clock(PTS,1200,123,COUNT,SPEED)
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(folder),start_frame=START,
             frame_count=COUNT*len(sources),alpha_mode=mode)
    path=folder/"manifest.json"
    assert r["manifest_sha256"]==file_sha(path)
    m=json.loads(path.read_text())
    assert m["working_domain"]=="scene_linear" and m["output_transform_applied"] is False
    assert len(m["frames"])==COUNT*len(sources)
    rows=[]
    for j,item in enumerate(m["frames"]):
        i=j//COUNT;local=j%COUNT;record=START+j
        p=folder/item["file"]
        assert item["sha256"]==file_sha(p) and item["frame"]==record
        got=pixels(p,gamut,mode,record)
        ref=frame_oracle(sources[i],ords[local],gamut)
        if edited and i==1:ref=creative(ref,3,-2,.75,mode)
        rows.append(dict(record=record,source=i,native_ordinal=ords[local],source_query_ms=str(queries[local]),
                         **check(got,ref,f"source {i}, native {ords[local]}, {folder.name}")))
    # Mutate only outside source aperture LUMA. Native source bytes differ;
    # complete final magnified source frames remain exactly identical.
    assert [x["rgba_sha256"] for x in rows[COUNT*2:COUNT*3]]==[x["rgba_sha256"] for x in rows[COUNT*3:COUNT*4]]
    return rows


def run(engine,out,sources,baseline):
    report={}
    with Kimo(str(engine)) as k:
        k.call("new_project",width=CANVAS[0],height=CANVAS[1],fps=float(RATE),render_quality="current")
        k.call("project_set",auto_motion_blur=0)
        k.call("set_color_pipeline",settings=settings(0))
        tr=k.call("add_track")["track_id"]
        ids=[];clips=[]
        for i,(path,pf,w,h,raw,is_hlg,profile) in enumerate(sources):
            aid=k.call("import_media",path=str(path))["asset_id"]
            clip=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START+i*COUNT),
                        duration=sec(COUNT),in_point=.123)["clip_id"]
            args={"asset_id":aid,"enabled":True,**({"source_color":HLG} if is_hlg else {})}
            if baseline:
                return {"baseline_refusal":checked_refusal(k,"set_original_vfr_conform","native-size",**args)}
            if i==0:
                report["unreviewed_mismatch"]=checked_refusal(k,"set_original_vfr_conform","native-size",**args)
            q=k.call("set_original_vfr_conform",**args,reformat=profile)
            a=q["aperture_reformat"]
            assert a["profile"]==profile and a["transparent_exterior"] is True and not a["implicit_fit"]
            binding=k.call("get_project")["editorial"]["original_vfr"][aid]
            assert binding["reformat"]==profile and binding["original_sha256"]==file_sha(path)
            assert (binding["width"],binding["height"])==(w,h) and binding["presentation_ticks"]==PTS
            field="native_10bit_yuv_frame_sha256" if is_hlg else "native_yuv420p_frame_sha256"
            assert binding[field]==list(map(digest,raw))
            k.call("set_speed",clip_id=clip,speed=float(SPEED))
            ids.append(aid);clips.append(clip)
        inspected={v["asset_id"]:v for v in k.call("inspect_color_pipeline")["media_input_contracts"]}
        for aid,src in zip(ids,sources,strict=True):
            assert inspected[aid]["native_aperture_reformat"]==src[-1]
        report["rec709"]=export(k,out/"rec709",0,sources,"associated")
        k.call("set_color_pipeline",settings=settings(3))
        report["acescg"]=export(k,out/"acescg",3,sources,"associated")
        for key,val in [("x",3),("y",-2),("opacity",.75)]:prop(k,clips[1],key,val)
        k.call("add_managed_linear_effect",clip_id=clips[1],kind="linear_grade",params=GRADE)
        report["edited_associated"]=export(k,out/"edited-associated",3,sources,"associated",True)
        k.call("split_clip",clip_id=clips[1],at=sec(START+COUNT+2))
        saved=out/"mixed-aperture-edits.kimo";k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text());assert doc["kimo"]["schema_version"]==31
        k.call("load_project",path=str(saved))
        report["edited_reopen"]=export(k,out/"edited-straight-reopen",3,sources,"straight",True)
        # Atomically re-review only optical geometry against the same native
        # bytes, then prove actual area-crop isolation on the same pair.
        area_sources=list(sources)
        for idx in (2,3):
            old_binding=deepcopy(doc["editorial"]["original_vfr"][ids[idx]])
            area=spec([3,2,36,24],[10,4,24,16],"pixel_area")
            k.call("set_original_vfr_conform",asset_id=ids[idx],enabled=True,source_color=HLG,reformat=area)
            new_binding=k.call("get_project")["editorial"]["original_vfr"][ids[idx]]
            old_binding["reformat"]=area
            assert new_binding==old_binding
            area_sources[idx]=(*sources[idx][:-1],area)
        report["reviewed_area_variant"]=export(k,out/"reviewed-area-variant",3,area_sources,"associated",True)
        k.call("load_project",path=str(saved))
        refuse=report["refusals"]={}
        aid=ids[0];args=dict(asset_id=aid,enabled=True)
        refuse["omitted_reformat"]=checked_refusal(k,"set_original_vfr_conform","requires explicitly supplied reformat",**args)
        for name,geom,reason in [
            ("out_of_source",spec([14,8,132,72],[9,10,110,60]),"rectangle"),
            ("stretch",spec([6,8,132,72],[9,10,111,60]),"aspect"),
            ("implicit_magnification",spec([0,0,33,18],[9,10,110,60]),"downsampling"),
            ("wrong_canvas",dict(sources[0][-1],canvas=[130,80]),"canvas"),
            ("unbounded_magnification",spec([0,0,11,6],[9,10,110,60],"lanczos3_magnify"),"enlargement"),
        ]:refuse[name]=checked_refusal(k,"set_original_vfr_conform",reason,**args,reformat=geom)
        refuse["unmanaged"]=checked_refusal(k,"set_color_pipeline","native 10-bit VFR requires",settings={"enabled":False})
        refuse["record_resize"]=checked_refusal(k,"project_set","canvas conflicts",width=130)
        refuse["generic_fit"]=checked_refusal(k,"add_clip","no generic clip fit",track_id=tr,
            source_type="media",asset_id=aid,start=sec(START+len(sources)*COUNT+1),
            duration=sec(1),in_point=.123,fit="cover")
        k.call("set_track",track_id=tr,locked=True)
        refuse["locked"]=checked_refusal(k,"set_original_vfr_conform","locked",**args,reformat=sources[0][-1])
        k.call("set_track",track_id=tr,locked=False)
        for name in ("downgraded_schema","forged_geometry"):
            bad=deepcopy(doc)
            if name=="downgraded_schema":bad["kimo"]["schema_version"]=30
            else:bad["editorial"]["original_vfr"][aid]["reformat"]["source_rect"]=[14,8,132,72]
            f=out/(name+".kimo");f.write_text(json.dumps(bad))
            refuse[name]=checked_refusal(k,"load_project","schema_version 31" if name=="downgraded_schema" else "rectangle",path=str(f))
        bad=deepcopy(doc);bad["editorial"]["original_vfr"][aid]["presentation_ticks"][1]+=1
        f=out/"forged-clock.kimo";f.write_text(json.dumps(bad));k.call("load_project",path=str(f))
        still=out/"existing-master.exr";still.write_bytes(b"prior master")
        refuse["forged_clock"]=checked_refusal(k,"render_float_exr","persisted original-native VFR map differs",time=sec(START),path=str(still))
        assert still.read_bytes()==b"prior master"
        k.call("load_project",path=str(saved))
        # Same-size/time changed source; prove no partial sequence or replacement.
        source=sources[0][0];buf=source.read_bytes();st=source.stat();changed=bytearray(buf);changed[-1]^=1
        try:
            source.write_bytes(changed);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
            refuse["same_stat_master"]=checked_refusal(k,"render_float_exr","changed",time=sec(START),path=str(still))
            refuse["same_stat_sequence"]=checked_refusal(k,"export_scene_linear_exr_sequence","changed",
                dest_dir=str(out/"unpublished"),start_frame=START,frame_count=1,alpha_mode="associated")
            assert still.read_bytes()==b"prior master" and not (out/"unpublished").exists()
        finally:
            source.write_bytes(buf);os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
        # Delete every referring clip (including split half); aperture still
        # persists and the schema gate protects an unused source interpretation.
        for c in k.call("get_project")["tracks"][0]["clips"]:
            k.call("delete_clip",clip_id=c["id"])
        unused=out/"unused-apertures.kimo";k.call("save_project",path=str(unused))
        assert json.loads(unused.read_text())["kimo"]["schema_version"]==31
    return report


def panel(out,sources):
    dst=out/"edited-straight-reopen";manifest=json.loads((dst/"manifest.json").read_text())
    canvas=Image.new("RGB",(640,360),(19,23,28));draw=ImageDraw.Draw(canvas)
    for x,i,label in [(0,0,"CC0 Mount Hood | 144×90 BT.709 → optical aperture"),
                      (320,1,"CC0 speedboat | 192×108 HLG → ACEScg grade")]:
        item=manifest["frames"][i*COUNT+2];frame=pixels(dst/item["file"],3,"straight",START+i*COUNT+2)
        rgb=frame[...,:3] @ matrix(ACESCG,REC709).T
        rgb=np.clip(rgb,0,1)
        rgb=np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)
        yy,xx=np.indices(frame.shape[:2]);back=np.where((xx//8+yy//8)%2==0,.13,.24)
        rgb=rgb*frame[...,3,None]+back[...,None]*(1-frame[...,3,None])
        canvas.paste(Image.fromarray(np.rint(rgb*255).astype("u1")).resize((320,200)),(x,26))
        draw.text((x+3,231),label,fill="white")
        p= sources[i][-1]
        draw.text((x+4,247),f"crop {p['source_rect']} → rect {p['destination_rect']}",fill="white")
    draw.text((6,273),"Same 128×80 scene-linear timeline | independent native PTS + pixel-word proofs",fill="white")
    draw.text((6,289),"Exact area shrink | explicit hard transparency over checker | display-only sRGB view",fill="white")
    draw.text((6,305),"Stock derivatives: bellergy + Pastelitodepapa (CC0); not HDR camera capture.",fill="white")
    canvas.save(out/"mixed-camera-apertures.png")


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("speedboat","mount","out","engine","legacy-engine"):
        ap.add_argument("--"+key,type=Path,required=key in ("speedboat","mount","out"))
    ap.add_argument("--fixtures-only",action="store_true")
    a=ap.parse_args()
    if not a.fixtures_only and not(a.engine and a.legacy_engine):
        ap.error("--engine and --legacy-engine required for native proof")
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    speed,mount=a.speedboat.resolve(),a.mount.resolve()
    assert file_sha(speed)==STOCK_SHA and file_sha(mount)==MT_SHA
    sources=create_fixtures(out,speed,mount)
    result={"SDK":OpenEXR.__version__,"speedboat_sha256":STOCK_SHA,"mount_sha256":MT_SHA,"fixtures_only":a.fixtures_only,
        "source_credit":"Mount Hood, Pastelitodepapa and speedboat, bellergy; CC0. Authored tag/PTS derivatives; not HDR acquisition.",
        "native_sources":[dict(source_sha256=file_sha(p),format=pf,width=w,height=h,native_bytes=sum(map(len,raw)),
            frame_sha256=list(map(digest,raw)),scene_hlg=is_hlg,profile=geom) for p,pf,w,h,raw,is_hlg,geom in sources]}
    # Always validate independent exact geometry/known overshoots before native.
    for i in range(2):
        f=frame_oracle(sources[2],i,3);v=frame_oracle(sources[3],i,3)
        assert np.array_equal(f,v) and np.any(f[...,:3]<0) and np.any(f[...,:3]>1)
    if a.legacy_engine:
        old=a.legacy_engine.resolve()
        result["legacy_engine_sha256"]=file_sha(old)
        result.update(run(old,out,sources,True))
        p8=out/"legacy-v1.mp4";r8=make_synthetic(p8,96,64)
        p10=out/"legacy-v2.mp4";r10=make_authored(p10,P422)
        ph=out/"legacy-v3.mp4";rh=encode(ph,P420,96,64,synth(P420,96,64))
        old_inputs=[(p8,"yuv420p",r8,False),(p10,P422,r10,False),(ph,P420,rh,True)]
        wire,old_cmp=cut_project(old,out/"legacy-baseline-cuts",old_inputs)
        result["legacy_checkpoint_wire_sha256"]=digest(wire)
    if not a.fixtures_only:
        new=a.engine.resolve()
        result["engine_sha256"]=file_sha(new)
        assert result["engine_sha256"]!=result["legacy_engine_sha256"]
        result["native"]=run(new,out,sources,False)
        with Kimo(str(old)) as k:
            result["legacy_reader_refusal"]=checked_refusal(k,"load_project","schema_version 31 is newer",path=str(out/"unused-apertures.kimo"))
        newwire,newcmp=cut_project(new,out/"legacy-candidate-cuts",old_inputs)
        assert newwire==wire
        assert [v["rgba_sha256"] for v in newcmp]==[v["rgba_sha256"] for v in old_cmp]
        result["legacy_exact"]={"binding_wire_bytes":len(wire),"rgba_bytes":sum(v["rgba_bytes"] for v in newcmp),
            "source_versions":[1,2,3],"wire_sha256":digest(wire),"frames":[v["rgba_sha256"] for v in newcmp]}
        panel(out,sources)
    report=out/"proof.json";report.write_text(json.dumps(result,indent=2)+"\n")
    print("native aperture proof SHA256",file_sha(report),flush=True)

if __name__=="__main__":main()

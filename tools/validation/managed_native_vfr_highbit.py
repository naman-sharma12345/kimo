"""Independent native 10-bit BT.709 VFR proof, exact 4:2:0 and 4:2:2 code words.

Real stock is a documented 10-bit derivative of an 8-bit CC0 source, not a
claim of 10-bit camera capture. Independent authored 10-bit patterns prove
sub-8-bit code detail and vertical 4:2:2 chroma. All native PTS/hash evidence
is independently decoded and every SDK-read output pixel is compared.
"""
import argparse
from bisect import bisect_right
from copy import deepcopy
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import subprocess

import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw

from managed_native_vfr_stock import RATE,START,sec,settings,expected,lanczos,append_padding,make_synthetic,rec709_native
from managed_vfr_creative_stock import GRADE,prop,pixels,compare,sequence,checked_refusal
from verified_vfr_stock import Kimo,author,file_sha,show

P420="yuv420p10le"
P422="yuv422p10le"
TAG=["-color_range","tv","-colorspace","bt709","-color_primaries","bt709","-color_trc","bt709","-chroma_sample_location","left"]

def dims(pf,w,h):return (w if pf=="yuv444p10le" else w//2,h//2 if pf==P420 else h)
def framebytes(pf,w,h):
    cw,ch=dims(pf,w,h);return 2*(w*h+2*cw*ch)

def native(path,pf):
    return subprocess.check_output(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(path),
        "-map","0:v:0","-an","-sn","-dn","-threads:v","1","-pix_fmt","+"+pf,
        "-fps_mode","passthrough","-f","rawvideo","-"])

def inventory(path,pf,w,h,pts):
    q=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_streams","-show_frames","-of","json",str(path)]))
    assert len(q["streams"])==1
    for v in [q["streams"][0],*q["frames"]]:
        assert (v["pix_fmt"],v["width"],v["height"],v["sample_aspect_ratio"])==(pf,w,h,"1:1"),v
        assert (v["color_range"],v["color_space"],v["color_primaries"],v["color_transfer"],v["chroma_location"])==("tv","bt709","bt709","bt709","left"),v
    assert [v["pts"] for v in q["frames"]]==pts
    assert all(v["pts"]==v["best_effort_timestamp"] for v in q["frames"])
    raw=native(path,pf);n=framebytes(pf,w,h);assert len(raw)==len(pts)*n
    words=np.frombuffer(raw,dtype="<u2");assert words.max()<=1023
    data=subprocess.check_output(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(path),"-map","0:v:0","-an","-sn","-dn",
        "-pix_fmt","+"+pf,"-c:v","rawvideo","-threads:v","1","-enc_time_base","1:1000","-fps_mode","passthrough","-f","framehash","-hash","sha256","-"]).decode()
    hashes=[]
    for i,line in enumerate(v for v in data.splitlines() if not v.startswith("#")):
        _,dts,p,d,size,sha=map(str.strip,line.split(","))
        assert int(p)==int(dts)==pts[i] and int(size)==n and int(d)>0
        assert sha==hashlib.sha256(raw[i*n:(i+1)*n]).hexdigest()
        hashes.append(sha)
    assert len(hashes)==len(pts)
    return raw,hashes

def make_authored(path,pf,w=96,h=64,location="left"):
    cw,ch=dims(pf,w,h)
    y,x=np.indices((h,w));cy,cx=np.indices((ch,cw));samples=[]
    for i in range(30):
        yy=((11*x+29*y+19*i)%1024).astype("<u2")
        cb=((203*cx+311*cy+7*i)%1024).astype("<u2")
        cr=((721-109*cx+215*cy+11*i)%1024).astype("<u2")
        # Neutral top panel isolates four neighboring luma code words.
        yy[:8,:]=500+(x[:8,:]%4)
        neutral_rows=4 if pf==P420 else 8
        cb[:neutral_rows,:]=512;cr[:neutral_rows,:]=512
        # For 4:2:2 each alternate native chroma row is physically distinct.
        if pf==P422:
            yy[16:28,:]=384
            cb[16:28,:]=np.where(cy[16:28,:]%2,864,160)
            cr[16:28,:]=np.where(cy[16:28,:]%2,128,896)
        samples.append(b"".join(v.tobytes() for v in (yy,cb,cr)))
    tag=TAG[:-1]+[location]
    x264="colorprim=bt709:transfer=bt709:colormatrix=bt709"
    if location=="center":x264+=":chromaloc=1"
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","rawvideo","-pix_fmt",pf,"-s",f"{w}x{h}","-r","25",*tag,
        "-i","-","-vf","select=not(eq(n\\,4)+eq(n\\,12)),setsar=1","-filter_threads","1","-an","-c:v","libx264","-qp","0","-g","1","-bf","0",
        "-pix_fmt",pf,"-threads:v","1","-x264-params",x264,*tag,"-enc_time_base","1:1000","-video_track_timescale","1000","-fps_mode","passthrough","-f","mp4","-n",str(path)],
        input=b"".join(samples),check=True)
    want=b"".join(p for i,p in enumerate(samples) if i not in (4,12))
    assert native(path,pf)==want,("10-bit authored native samples changed",pf)
    return want

def make_stock(stock,path,pf):
    filt=f"scale=320:180:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,format={pf},setsar=1"
    inp=["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(stock),"-an","-vf",filt,"-frames:v","24","-filter_threads","1"]
    subprocess.run(inp+["-c:v","libx264","-qp","0","-g","1","-bf","0","-pix_fmt",pf,"-threads:v","1","-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709",
        *TAG,"-enc_time_base","1:1000","-video_track_timescale","1000","-fps_mode","passthrough","-f","mp4","-n",str(path)],check=True)
    separate=subprocess.check_output(inp+["-pix_fmt",pf,"-threads:v","1","-fps_mode","passthrough","-f","rawvideo","-"])
    assert native(path,pf)==separate,("10-bit stock derivative native words changed",pf)
    return separate

def oracle_native(raw,pf,w,h):
    """Full independent native Y'CbCr -> signed linear RGB, no byte conversion."""
    words=np.frombuffer(raw,dtype="<u2");cw,ch=dims(pf,w,h);n=w*h;cn=cw*ch
    assert len(words)==n+2*cn
    xi,xw=lanczos(np.arange(w,dtype=np.float64)/2,cw)
    if pf==P420:
        yi,yw=lanczos((np.arange(h,dtype=np.float64)-.5)/2,ch)
    def lift(v):
        plane=(v.astype(np.float64).reshape(ch,cw)-512)/896
        a=np.einsum("hxt,xt->hx",plane[:,xi],xw,optimize=False)
        # 4:2:2 is not vertically subsampled. Preserve every original row.
        return np.einsum("ytx,yt->yx",a[yi,:],yw,optimize=False) if pf==P420 else a
    l=(words[:n].astype(np.float64).reshape(h,w)-64)/876
    u=lift(words[n:n+cn]);v=lift(words[n+cn:])
    r=l+1.5748*v;b=l+1.8556*u;g=(l-.2126*r-.0722*b)/.7152
    rgb=np.stack([r,g,b],axis=-1)
    return np.where(abs(rgb)<.081,rgb/4.5,np.sign(rgb)*((abs(rgb)+.099)/1.099)**(1/.45))

def frames(raw,pf,w,h,gamut):
    n=framebytes(pf,w,h)
    return [expected(oracle_native(raw[i:i+n],pf,w,h),gamut) for i in range(0,len(raw),n)]

def clock(pts,end,source_ms,count,speed=Fraction(1)):
    query=[Fraction(source_ms)+1000*i*speed/RATE for i in range(count)]
    assert query[-1]<end and Fraction(source_ms)+1000*count*speed/RATE<=end
    return [bisect_right(pts,t)-1 for t in query],query

def setup(k,src,w,h,source_ms,count,gamut):
    k.call("new_project",width=w,height=h,fps=float(RATE),render_quality="current")
    k.call("project_set",auto_motion_blur=0)
    aid=k.call("import_media",path=str(src))["asset_id"];tr=k.call("add_track")["track_id"]
    cl=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START),duration=sec(count),in_point=source_ms/1000)["clip_id"]
    k.call("set_color_pipeline",settings=settings(gamut))
    return aid,tr,cl

def fixture(engine,folder,src,pf,w,h,source_ms,end,pts,raw,hashes,negative,baseline):
    folder.mkdir();count=12
    ords,_=clock(pts,end,source_ms,count)
    result={"native_pixel_format":pf,"native_source_frames":len(pts),"native_YUV_bytes":len(raw),"original_sha256":file_sha(src),
            "native_hashes":hashes,"pts":pts,"native_low_two_bit_classes":sorted(set((np.frombuffer(raw,dtype="<u2")%4).tolist()))}
    assert result["native_low_two_bit_classes"]==[0,1,2,3]
    with Kimo(str(engine)) as k:
        aid,tr,clip=setup(k,src,w,h,source_ms,count,0)
        if baseline:
            result["baseline_refusal"]=checked_refusal(k,"set_original_vfr_conform","8-bit",asset_id=aid,enabled=True);return result
        r=k.call("set_original_vfr_conform",asset_id=aid,enabled=True)
        q=r["working_color"]
        assert q["native_code_bits"]==10 and q["native_word_endian"]=="little" and q["native_pixel_format"]==pf and q["binding_version"]==2
        assert q["unsigned_rgb_intermediate"] is False and q["source_excursions_clamped"] is False
        binding=k.call("get_project")["editorial"]["original_vfr"][aid]
        assert binding["version"]==2 and binding["native_layout"]==pf and binding["native_10bit_yuv_frame_sha256"]==hashes
        assert "native_yuv420p_frame_sha256" not in binding
        rf=START+5
        f0=frames(raw,pf,w,h,0)
        plain=folder/"plain-linear-rec709.exr";k.call("render_float_exr",time=sec(rf),path=str(plain))
        got=pixels(plain,0);result["plain_rec709"]=compare(got,f0[ords[5]],"complete 10-bit Rec709")
        if w==96:
            # Four neighboring 10-bit luma values have the same 8-bit floor.
            low=got[0,0:4,0];assert len(set(low.tolist()))==4
            result["low_bit_linear_values"]=low.tolist()
            if pf==P422:
                row=got[16:28,4,:3];assert np.max(abs(row[0]-row[1]))>.2
                assert np.array_equal(row[::2],np.broadcast_to(row[0],row[::2].shape))
                assert np.array_equal(row[1::2],np.broadcast_to(row[1],row[1::2].shape))
                result["alternating_422_rows_linear_rgb"]=row[:2].tolist()
        k.call("set_color_pipeline",settings=settings(3))
        f3=frames(raw,pf,w,h,3)
        p3=folder/"plain-linear-acescg.exr";k.call("render_float_exr",time=sec(rf),path=str(p3))
        result["plain_acescg"]=compare(pixels(p3,3),f3[ords[5]],"complete 10-bit ACEScg")
        k.call("set_speed",clip_id=clip,speed=1000/1001)
        ords,query=clock(pts,end,source_ms,count,Fraction(1000,1001))
        result["retimed_source_queries"]=[str(v) for v in query]
        for key,val in [("x",7),("y",-5),("opacity",.625)]:prop(k,clip,key,val)
        k.call("add_managed_linear_effect",clip_id=clip,kind="linear_grade",params=GRADE)
        result["associated"]=sequence(k,folder/"associated",3,"associated",START,count,f3,ords,7,-5,.625)
        result["straight"]=sequence(k,folder/"straight",3,"straight",START,count,f3,ords,7,-5,.625)
        right=k.call("split_clip",clip_id=clip,at=sec(START+5))["right_clip_id"]
        saved=folder/"highbit-split.kimo";k.call("save_project",path=str(saved))
        doc=json.loads(saved.read_text());assert doc["kimo"]["schema_version"]==29
        assert doc["editorial"]["original_vfr"][aid]==binding
        k.call("load_project",path=str(saved))
        result["split_reopen"]=sequence(k,folder/"split-reopen",3,"associated",START,count,f3,ords,7,-5,.625)
        assert [s["rgba_sha256"] for s in result["associated"]]==[s["rgba_sha256"] for s in result["split_reopen"]]
        errors={}
        if negative:
            errors["unmanaged"]=checked_refusal(k,"set_color_pipeline","native 10-bit VFR requires",settings={"enabled":False})
            errors["clip_override"]=checked_refusal(k,"set_clip_input_color","plain forward",clip_id=right,gamut=0,transfer=8)
            for key,reason in [("old_schema","schema_version 29"),("ambiguous_hashes","inventories conflict"),("missing_layout","inventories conflict"),("wrong_version","inventories conflict")]:
                bad=deepcopy(doc);v=bad["editorial"]["original_vfr"][aid]
                if key=="old_schema":bad["kimo"]["schema_version"]=28
                elif key=="ambiguous_hashes":v["native_yuv420p_frame_sha256"]=v["native_10bit_yuv_frame_sha256"]
                elif key=="missing_layout":del v["native_layout"]
                else:v["version"]=1
                f=folder/(key+".kimo");f.write_text(json.dumps(bad))
                errors[key]=checked_refusal(k,"load_project",reason,path=str(f))
            bad=deepcopy(doc);bad["editorial"]["original_vfr"][aid]["native_layout"]=P422 if pf==P420 else P420
            forged=folder/"forged-layout.kimo";forged.write_text(json.dumps(bad))
            k.call("load_project",path=str(forged));prior=file_sha(p3)
            errors["forged_layout"]=checked_refusal(k,"render_float_exr","persisted original-native VFR map differs",time=sec(rf),path=str(p3))
            assert file_sha(p3)==prior;k.call("load_project",path=str(saved))
            original=src.read_bytes();st=src.stat()
            try:
                alter=bytearray(original);alter[-1]^=1;src.write_bytes(alter);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
                assert src.stat().st_size==st.st_size and src.stat().st_mtime_ns==st.st_mtime_ns
                errors["same_stat_still"]=checked_refusal(k,"render_float_exr","changed",time=sec(rf),path=str(p3))
                bad_dir=folder/"stale-unpublished"
                errors["same_stat_sequence"]=checked_refusal(k,"export_scene_linear_exr_sequence","changed",dest_dir=str(bad_dir),start_frame=rf,frame_count=1,alpha_mode="associated")
                assert file_sha(p3)==prior and not bad_dir.exists()
            finally:src.write_bytes(original);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
        result["refusals"]=errors
    assert file_sha(src)==result["original_sha256"]
    return result

def mixed(engine,folder,src8,raw8,src420,raw420,src422,raw422,synthpts):
    folder.mkdir();w,h=96,64;count=4
    with Kimo(str(engine)) as k:
        k.call("new_project",width=w,height=h,fps=float(RATE),render_quality="current")
        k.call("set_color_pipeline",settings=settings(3))
        tr=k.call("add_track")["track_id"]
        expected_frames=[];assets=[];records=[]
        for i,(src,raw,pf) in enumerate([(src8,raw8,"yuv420p"),(src420,raw420,P420),(src422,raw422,P422)]):
            aid=k.call("import_media",path=str(src))["asset_id"]
            cl=k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=sec(START+i*count),duration=sec(count),in_point=.123)["clip_id"]
            k.call("set_original_vfr_conform",asset_id=aid,enabled=True)
            ords,_=clock(synthpts,1200,123,count)
            if i==0:
                n=w*h*3//2;f=[expected(rec709_native(raw[j:j+n],w,h),3) for j in range(0,len(raw),n)]
            else:f=frames(raw,pf,w,h,3)
            expected_frames.extend(f[j] for j in ords);assets.append(aid);records.extend((pf,j) for j in ords)
        dest=folder/"mixed"
        r=k.call("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=START,frame_count=3*count,alpha_mode="straight")
        m=json.loads((dest/"manifest.json").read_text());assert r["manifest_sha256"]==file_sha(dest/"manifest.json")
        cmp=[]
        for i,rec in enumerate(m["frames"]):
            file=dest/rec["file"];assert rec["sha256"]==file_sha(file)
            cmp.append(compare(pixels(file,3,"straight",START+i),expected_frames[i],records[i]))
        saved=folder/"mixed.kimo";k.call("save_project",path=str(saved));doc=json.loads(saved.read_text())
        assert doc["kimo"]["schema_version"]==29
        b=doc["editorial"]["original_vfr"][assets[0]]
        assert b["version"]==1 and "native_layout" not in b and "native_10bit_yuv_frame_sha256" not in b
        assert b["native_yuv420p_frame_sha256"]==[hashlib.sha256(raw8[i:i+n]).hexdigest() for i in range(0,len(raw8),n)]
        # Presence of an unused high-bit binding still prevents old-reader use.
        for c in doc["tracks"][0]["clips"][1:]:k.call("delete_clip",clip_id=c["id"])
        k.call("save_project",path=str(folder/"unused-highbit.kimo"))
        assert json.loads((folder/"unused-highbit.kimo").read_text())["kimo"]["schema_version"]==29
        for aid in assets[1:]:k.call("set_original_vfr_conform",asset_id=aid,enabled=False)
        k.call("save_project",path=str(folder/"legacy-v1-only.kimo"))
        assert json.loads((folder/"legacy-v1-only.kimo").read_text())["kimo"]["schema_version"]==26
    return {"records":records,"output":cmp,"legacy_binding":b}

def dynamic_siting(engine,folder,left,center):
    # Actual AVC per-picture metadata change behind a stream-level left tag.
    # Copy encoded NAL units, not a fabricated persisted binding.
    folder.mkdir()
    manifest=folder/"concat.txt"
    # The generated basenames contain no quoting characters. Relative links
    # keep the manifest relocatable even when the outer work path contains spaces.
    rel=[os.path.relpath(v,folder).replace("\\","/") for v in (left,center)]
    assert all("'" not in x for x in rel)
    manifest.write_text("".join(f"file '{x}'\n" for x in rel))
    movie=folder/"changed-per-picture-siting.mp4"
    subprocess.run(["ffmpeg","-v","error","-nostdin","-f","concat","-safe","0","-i",str(manifest),"-c","copy","-an","-n",str(movie)],check=True)
    q=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_streams","-show_frames","-of","json",str(movie)]))
    assert q["streams"][0]["pix_fmt"]==P420 and q["streams"][0]["chroma_location"]=="left"
    assert [f["chroma_location"] for f in q["frames"]]==["left"]*28+["center"]*28
    with Kimo(str(engine)) as k:
        k.call("new_project",width=96,height=64,fps=float(RATE),render_quality="current")
        k.call("set_color_pipeline",settings=settings(3))
        aid=k.call("import_media",path=str(movie))["asset_id"]
        error=checked_refusal(k,"set_original_vfr_conform","per-picture interpretation at ordinal 28",asset_id=aid,enabled=True)
    return {"source_sha256":file_sha(movie),"initial_stream_tag":"left","decoded_left_pictures":28,
            "decoded_center_pictures":28,"first_conflicting_native_ordinal":28,"refusal":error}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    ap.add_argument("--baseline-refusal-only",action="store_true")
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);engine=a.engine.resolve();stock=a.stock.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    realpts=[v["best_effort_timestamp"] for v in show(stock)["frames"][:24]]
    synthpts=[i*40 for i in range(30) if i not in (4,12)]
    result={"engine_sha256":file_sha(engine),"openexr_sdk":exr.__version__,"stock_sha256":file_sha(stock),"baseline_refusal_only":a.baseline_refusal_only}
    synth={}
    for pf in (P420,P422):
        src=out/(pf+"-real-stock.mp4");authored=make_stock(stock,src,pf);append_padding(src)
        raw,hashes=inventory(src,pf,320,180,realpts);assert raw==authored
        result[pf+"_real"]=fixture(engine,out/(pf+"-real"),src,pf,320,180,137,1000,realpts,raw,hashes,False,a.baseline_refusal_only)
        src=out/(pf+"-authored.mp4");authored=make_authored(src,pf);append_padding(src)
        raw,hashes=inventory(src,pf,96,64,synthpts);assert raw==authored;synth[pf]=(src,raw)
        result[pf+"_synthetic"]=fixture(engine,out/(pf+"-synthetic"),src,pf,96,64,123,1200,synthpts,raw,hashes,True,a.baseline_refusal_only)
    if not a.baseline_refusal_only:
        src8=out/"legacy-8bit-authored.mp4";raw8=make_synthetic(src8,96,64)
        result["mixed_8_10bit"]=mixed(engine,out/"mixed-project",src8,raw8,*synth[P420],*synth[P422],synthpts)
        # Explicit incompatible chroma siting and native layout, not forged tags.
        wrong=out/"wrong-center-chroma.mp4";make_authored(wrong,P420,location="center")
        assert show(wrong)["streams"][0]["chroma_location"]=="center"
        bad_layout=out/"unsupported-444.mp4";make_authored(bad_layout,"yuv444p10le")
        with Kimo(str(engine)) as k:
            k.call("new_project",width=96,height=64,fps=float(RATE),render_quality="current")
            k.call("set_color_pipeline",settings=settings(3))
            for label,src,reason in [("wrong_center",wrong,"left-sited"),("unsupported_444",bad_layout,"explicit yuv420p")]:
                aid=k.call("import_media",path=str(src))["asset_id"]
                result[label]=checked_refusal(k,"set_original_vfr_conform",reason,asset_id=aid,enabled=True)
        result["dynamic_per_picture_siting"]=dynamic_siting(engine,out/"dynamic-siting",synth[P420][0],wrong)
    (out/"proof.json").write_text(json.dumps(result,indent=2));print("proof SHA256",file_sha(out/"proof.json"))
if __name__=="__main__":main()

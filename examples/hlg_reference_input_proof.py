"""Native Kimo HLG-source light -> PQ16/reference HLG16 proof.
Usage: python examples/hlg_reference_input_proof.py binary new_output [--baseline old_binary]
Tiny independently generated tagged motion fixture; no network, music, or calibrated HDR display claim.
"""
import argparse,json,math,shutil,struct,subprocess
from pathlib import Path
from mcp_client import Kimo
from hlg_reference_delivery_proof import (
    W,H,FPS,T,WHITE,PEAK,raw,stream,float_tiff,tiff_payload,reject,
    display_nits,pq_code,pq_nits
)

PATCHES=[(0.,0.,0.),(.1,.1,.1),(.5,.5,.5),(.75,.75,.75),
         (.80,.4,.3),(.8,.7,.3),(1.,1.,1.),(.3,.85,.5)]
LEGACY=dict(enabled=True,linear_resample=True,working_gamut=1,input_gamut=1,
            input_transfer=7,output_gamut=1,output_transfer=7,reference_white=WHITE)
PQ=dict(LEGACY,output_transfer=6,hlg_input_reference_peak_nits=PEAK)
HLG=dict(PQ,output_transfer=7,hlg_reference_peak_nits=PEAK)
def frame(patches):
    row=b"".join(struct.pack("<HHHH",*(round(v*65535) for v in rgb),65535)*8 for rgb in patches)
    return row*H
def video(path,payload,transfer="arib-std-b67",yuv=False):
    pix,matrix,ran,rc,scale=("yuv420p10le","bt2020nc","limited","tv",
          "scale=in_range=pc:out_color_matrix=bt2020:out_range=tv,") if yuv else ("gbrp16le","gbr","full","pc","")
    codec=["-c:v","libx265","-crf","0","-x265-params","pools=1:frame-threads=1:log-level=error","-tag:v","hvc1"] if yuv else ["-c:v","ffv1"]
    subprocess.run(["ffmpeg","-v","error","-y","-f","rawvideo","-pix_fmt","rgba64le",
        "-s",f"{W}x{H}","-r",str(FPS),"-i","-","-frames:v","2",
        "-vf",f"{scale}format={pix},setparams=range={ran}:color_primaries=bt2020:color_trc={transfer}:colorspace={matrix}",
        "-color_range",rc,"-color_primaries","bt2020","-color_trc",transfer,
        "-colorspace","bt2020nc" if yuv else "rgb","-pix_fmt",pix,*codec,str(path)],input=payload,check=True)
    s=stream(path);assert s["color_transfer"]==transfer and s["color_primaries"]=="bt2020" and s["color_space"]==matrix and s["color_range"]==rc and s["nb_read_frames"]=="2",s
def png(path,px):
    subprocess.run(["ffmpeg","-v","error","-y","-f","rawvideo","-pix_fmt","rgba64le",
        "-s",f"{W}x{H}","-i","-","-frames:v","1",str(path)],input=px,check=True)
def compare(source,encoded,mode):
    assert len(source)==len(encoded) and len(source)>=W*H*8
    maximum=0.;max_nits=0.
    for src,dst in zip(struct.iter_unpack("<HHHH",source),struct.iter_unpack("<HHHH",encoded)):
        expect=display_nits([v/65535 for v in src[:3]])
        if mode=="pq":
            maximum=max(maximum,*(abs(dst[j]-pq_code(expect[j])*65535) for j in range(3)))
            max_nits=max(max_nits,*(abs(pq_nits(dst[j]/65535)-expect[j]) for j in range(3)))
        else:maximum=max(maximum,*(abs(src[j]-dst[j]) for j in range(3)))
        assert dst[3]==65535
    assert maximum<=2.,maximum
    return maximum,max_nits
def tags(path,mode,yuv=False):
    s=stream(path);assert (s["color_transfer"],s["color_primaries"],s["color_space"],s["color_range"],s["pix_fmt"],s["nb_read_frames"])==(
        "smpte2084" if mode=="pq" else "arib-std-b67","bt2020","bt2020nc" if yuv else "gbr",
        "tv" if yuv else "pc","yuv420p10le" if yuv else "gbrp16le","2"),s
    return s
def main():
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("output",type=Path);a.add_argument("--baseline",type=Path);a=a.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False)
    src=o/"source-hlg16.mkv"
    payload=frame(PATCHES)+frame(PATCHES[1:]+PATCHES[:1])
    video(src,payload)
    actual=raw(src);assert actual==payload
    size=W*H*8
    movie10=o/"source-hlg10.mp4";video(movie10,payload,yuv=True)
    png16=o/"source-hlg16.png";png(png16,payload[:size])
    bad=o/"wrong-transfer.mkv";video(bad,payload,transfer="bt709")
    res={"source_stream":stream(src),"source_HEVC10_stream":stream(movie10)}
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS)
        aid=k.call("import_media",path=str(src))["asset_id"]
        track=k.call("add_track")["track_id"]
        clip=k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=0,duration=T)["clip_id"]
        k.call("set_color_pipeline",settings=LEGACY)
        k.call("render_high_bit_still",time=0,path=str(o/"legacy-scene.png"))
        k.call("save_project",path=str(o/"legacy.kimo"))
        legacy=json.loads((o/"legacy.kimo").read_text())
        assert "hlg_input_reference_peak_nits" not in legacy["color_pipeline"] and legacy["kimo"]["schema_version"]==2
        k.call("set_color_pipeline",settings=PQ)
        for invalid in [dict(PQ,linear_resample=False),dict(PQ,input_gamut=0),
                        dict(PQ,output_transfer=7),dict(PQ,output_transfer=1)]:
            reject(k,"set_color_pipeline",settings=invalid)
        k.call("save_project",path=str(o/"reference-pq.kimo"))
        saved=json.loads((o/"reference-pq.kimo").read_text())
        assert saved["color_pipeline"]["hlg_input_reference_peak_nits"]==PEAK and saved["kimo"]["schema_version"]==3
        k.call("render_float_tiff",time=0,path=str(o/"display-linear.tiff"))
        tf=tiff_payload(o/"display-linear.tiff");assert len(tf)==W*H*16
        expected=0.
        for rgb,f in zip(struct.iter_unpack("<HHHH",actual[:size]),struct.iter_unpack("<ffff",tf)):
            nits=display_nits([v/65535 for v in rgb[:3]])
            expected=max(expected,*(abs(f[j]*WHITE-nits[j]) for j in range(3)))
            assert f[3]==1.
        assert expected<0.001,expected
        assert b"declared display-linear working master" in (o/"display-linear.tiff").read_bytes()
        res["source_reference_max_nits_error"]=expected
        for mode,q in [("pq",PQ),("hlg",HLG)]:
            k.call("set_color_pipeline",settings=q)
            k.call("render_high_bit_still",time=0,path=str(o/f"reference-{mode}.png"))
            s=raw(o/f"reference-{mode}.png");e,n=compare(actual[:size],s,mode)
            path=o/f"reference-{mode}.mkv";k.call("export_high_bit",path=str(path),format="ffv1_16",crf=0)
            b=raw(path);assert b[:size]==s and b[:size]!=b[size:]
            e,n=compare(actual,b,mode);res[mode+"_16bit_max_code_error"]=e;res[mode+"_max_nits_error"]=n
            res[mode+"_FFV1_still_video_exact"]=True;res[mode+"_stream"]=tags(path,mode)
            if mode=="pq":
                path=o/"pq-delivery.mp4";k.call("export_high_bit",path=str(path),format="hevc10",crf=0)
                res["PQ_HEVC10_stream"]=tags(path,mode,True)
                yuv=raw(path,"yuv420p10le",1);y=struct.unpack_from("<H",yuv,2*(W*24+28))[0]
                target=64+876*pq_code(display_nits([.75]*3)[0]);assert abs(y-target)<=5,(y,target)
                res["PQ_HEVC10_neutral_limited_code_error"]=abs(y-target)
        k.call("load_project",path=str(o/"reference-pq.kimo"))
        # Actual limited-range YUV input with matching stream declarations.
        aid10=k.call("import_media",path=str(movie10))["asset_id"]
        k.call("replace_clip_media",clip_id=clip,asset_id=aid10,in_point=0)
        k.call("render_high_bit_still",time=0,path=str(o/"input10-pq.png"))
        e,n=compare(raw(movie10,limit=1),raw(o/"input10-pq.png"),"pq")
        res["HLG10_YUV_to_PQ16_max_code_error"]=e
        # Actual caller-declared 16-bit RGB PNG input.
        aidpng=k.call("import_media",path=str(png16))["asset_id"]
        k.call("replace_clip_media",clip_id=clip,asset_id=aidpng,in_point=0)
        k.call("render_high_bit_still",time=0,path=str(o/"png-pq.png"))
        assert raw(o/"png-pq.png")==raw(o/"reference-pq.png")
        res["HLG16_PNG_matches_RGB_video"]=True
        # Reject mistagged bytes at delivery time even after a previously
        # validated source was cached. Preserve old destination contents.
        k.call("load_project",path=str(o/"reference-pq.kimo"))
        original=src.read_bytes();shutil.copyfile(bad,src)
        try:
            old=o/"prior.mkv";old.write_bytes(b"previous master")
            error=reject(k,"export_high_bit",path=str(old),format="ffv1_16")
            assert "matching Rec2020/HLG tags" in error,error
            assert old.read_bytes()==b"previous master"
            fresh=o/"fresh.mkv";reject(k,"export_high_bit",path=str(fresh),format="ffv1_16");assert not fresh.exists()
        finally:src.write_bytes(original)
        res["wrong_source_tags_rejected_preserving_master"]=True
        reject(k,"render_frame",time=0,path=str(o/"unsupported.png"))
        assert not (o/"unsupported.png").exists()
        # Late invalid encoded float sample, not merely a wrong source tag.
        late=o/"late-invalid.tiff";float_tiff(late,[(1.01*WHITE,.5*WHITE,.3*WHITE)]*8)
        aid=k.call("import_media",path=str(late))["asset_id"]
        k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=T,duration=1/FPS)
        old=o/"prior-late.mkv";old.write_bytes(b"previous master")
        error=reject(k,"export_high_bit",path=str(old),format="ffv1_16")
        assert "nominal finite encoded RGB0..1" in error,error
        assert old.read_bytes()==b"previous master"
        fresh=o/"fresh-late.mkv";reject(k,"export_high_bit",path=str(fresh),format="ffv1_16");assert not fresh.exists()
        assert not list(o.glob(".kimo-render-*"))
        res["late_invalid_HLG_samples_preserve_master_and_no_partial_output"]=True
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"legacy.kimo"))
            k.call("render_high_bit_still",time=0,path=str(o/"baseline-legacy.png"))
            error=reject(k,"load_project",path=str(o/"reference-pq.kimo"));assert "schema_version 3" in error,error
        assert raw(o/"legacy-scene.png")==raw(o/"baseline-legacy.png")
        res["legacy_scene_hlg_baseline_pixel_exact_and_schema3_rejected_by_old_reader"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

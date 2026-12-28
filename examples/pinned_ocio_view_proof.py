"""Native pinned OCIO 2.5.2 SDR view proof (tiny independent signal).
Usage: python examples/pinned_ocio_view_proof.py native_binary out [--baseline prior] [--default default_binary]
Requires official PyOpenColorIO 2.5.2 on PYTHONPATH/LD_LIBRARY_PATH and FFmpeg.
No network, no music, no claim of ACES certification or calibrated display.
"""
import argparse,hashlib,json,os,shutil,struct
from pathlib import Path
from mcp_client import Kimo
from hlg_reference_delivery_proof import (
    W,H,FPS,T,WHITE,raw,float_tiff,reject,stream,f32
)
import PyOpenColorIO as ocio
assert ocio.GetVersion()=="2.5.2"
P=Path(__file__).resolve().parent.parent/"crates/kimo-core/tests/data/pinned_rec709.ocio"
PATCHES=[(0.,0.,0.),(.02,.02,.02),(.18,.18,.18),(.5,.5,.5),
         (.12,.65,.3),(.8,.2,.3),(1.,.25,.5),(.05,.85,.85)]
SETTINGS=dict(enabled=True,linear_resample=True,working_gamut=0,input_gamut=0,input_transfer=0,
              output_gamut=0,output_transfer=1,reference_white=100.)
def expected(config,patches):
    c=ocio.Config.CreateFromStream(config.read_text());c.validate()
    cpu=c.getProcessor("LinearRec709","Reference monitor","Pinned sRGB example",ocio.TRANSFORM_DIR_FORWARD).getOptimizedCPUProcessor(ocio.OPTIMIZATION_NONE)
    row=[]
    for rgb in patches:
        out=cpu.applyRGB([f32(v) for v in rgb])
        row.extend([out]*8)
    return row*H
def code_error(data,values):
    assert len(data)==len(values)*8
    error=max(abs(p[i]-v[i]*65535) for p,v in zip(struct.iter_unpack("<HHHH",data),values) for i in range(3))
    assert error<=1.,error
    return error
def main():
    args=argparse.ArgumentParser(description=__doc__);args.add_argument("binary",type=Path);args.add_argument("output",type=Path);args.add_argument("--baseline",type=Path);args.add_argument("--default",type=Path);a=args.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False);config=o/"view.ocio";shutil.copyfile(P,config)
    s0,s1=o/"source0.tiff",o/"source1.tiff"
    patches1=PATCHES[1:]+PATCHES[:1]
    float_tiff(s0,[tuple(v*WHITE for v in rgb) for rgb in PATCHES])
    float_tiff(s1,[tuple(v*WHITE for v in rgb) for rgb in patches1])
    expect0,expect1=expected(config,PATCHES),expected(config,patches1)
    selection=dict(config_path=str(config),source="LinearRec709",display="Reference monitor",view="Pinned sRGB example",
                   input_gamut=0,output_gamut=0,output_transfer=1)
    digest=hashlib.sha256(config.read_bytes()).hexdigest()
    res={"ocio_version":ocio.GetVersion(),"config_sha256":digest}
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS)
        track=k.call("add_track")["track_id"]
        for source,start in [(s0,0),(s1,1/FPS)]:
            aid=k.call("import_media",path=str(source))["asset_id"]
            k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=start,duration=1/FPS)
        k.call("set_color_pipeline",settings=SETTINGS)
        k.call("save_project",path=str(o/"ordinary.kimo"))
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-before.png"))
        receipt=k.call("set_pinned_ocio_view_delivery",selection=selection,reference_white_nits=100)
        b=receipt["selection"]["pinned_reference_binding"]
        assert b==dict(config_sha256=digest,reference_white_nits=100.0,ocio_version="2.5.2"),b
        assert k.call("inspect_pinned_ocio_view_delivery")["ready"] is True
        k.call("save_project",path=str(o/"pinned.kimo"))
        assert json.loads((o/"pinned.kimo").read_text())["kimo"]["schema_version"]==18
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-after.png"))
        assert raw(o/"ordinary-before.png")==raw(o/"ordinary-after.png")
        offgrid=o/"offgrid.png";reject(k,"render_pinned_ocio_view_still",time=0.5/FPS,path=str(offgrid));assert not offgrid.exists()
        pinned0=k.call("render_pinned_ocio_view_still",time=0,path=str(o/"pinned0.png"))
        assert pinned0["frame_index"]==0 and pinned0["time"]==0
        k.call("render_pinned_ocio_view_still",time=1/FPS,path=str(o/"pinned1.png"))
        actual0=raw(o/"pinned0.png");actual1=raw(o/"pinned1.png")
        assert actual0!=raw(o/"ordinary-before.png") and actual0!=actual1
        assert all(px[3]==65535 for data in (actual0,actual1) for px in struct.iter_unpack("<HHHH",data))
        res["pinned_still_max_RGB16_code_error"]=max(code_error(actual0,expect0),code_error(actual1,expect1))
        res["both_stills_opaque_RGB16_canvas"]=True
        k.call("export_ocio_view_video",path=str(o/"pinned.mkv"),format="ffv1_16",crf=0)
        assert raw(o/"pinned.mkv")==actual0+actual1
        sm=stream(o/"pinned.mkv")
        assert (sm["pix_fmt"],sm["color_range"],sm["color_space"],sm["color_transfer"],sm["color_primaries"],sm["nb_read_frames"])==("gbrp16le","pc","gbr","iec61966-2-1","bt709","2"),sm
        res["FFV1_RGB16_native_still_master_exact"]=True;res["FFV1_stream"]=sm
        k.call("export_ocio_view_video",path=str(o/"pinned.mp4"),format="hevc10",crf=0)
        sh=stream(o/"pinned.mp4")
        assert (sh["pix_fmt"],sh["color_range"],sh["color_space"],sh["color_transfer"],sh["color_primaries"],sh["nb_read_frames"])==("yuv420p10le","tv","bt709","iec61966-2-1","bt709","2"),sh
        res["HEVC10_stream"]=sh
        # Quantization/chroma conversion at the interior of a constant patch.
        yuv=raw(o/"pinned.mp4","yuv420p10le",1)
        off=24*W+28;code=struct.unpack_from("<H",yuv,off*2)[0]
        y=64+876*sum(a*b for a,b in zip(expect0[off],[.2126,.7152,.0722]))
        assert abs(code-y)<=5,(code,y);res["HEVC10_limited_Y_code_error"]=abs(code-y)
        # Reopen exact binding; output same pixels, no config parse cache bypass.
        k.call("load_project",path=str(o/"pinned.kimo"))
        k.call("render_pinned_ocio_view_still",time=0,path=str(o/"reopened.png"))
        assert raw(o/"reopened.png")==actual0
        # Same byte count AND mtime, stale config must be detected by byte pin.
        origin=config.read_bytes();st=config.stat();changed=origin.replace(b"matrix: [0.5,",b"matrix: [0.6,");assert len(origin)==len(changed) and origin!=changed
        config.write_bytes(changed);os.utime(config,ns=(st.st_atime_ns,st.st_mtime_ns))
        old=o/"prior.mkv";old.write_bytes(b"previous master")
        try:
            assert k.call("inspect_pinned_ocio_view_delivery")["ready"] is False
            err=reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert "config bytes changed" in err,err
            assert old.read_bytes()==b"previous master"
            fresh=o/"fresh.mkv";reject(k,"export_ocio_view_video",path=str(fresh),format="ffv1_16");assert not fresh.exists()
            oldstill=o/"prior.png";oldstill.write_bytes(b"previous still")
            reject(k,"render_pinned_ocio_view_still",time=0,path=str(oldstill));assert oldstill.read_bytes()==b"previous still"
        finally:config.write_bytes(origin)
        k.call("set_color_pipeline",settings=dict(SETTINGS,reference_white=101.))
        assert k.call("inspect_pinned_ocio_view_delivery")["ready"] is False
        err=reject(k,"render_pinned_ocio_view_still",time=0,path=str(o/"stale-white.png"));assert "reference white stale" in err,err
        assert not (o/"stale-white.png").exists()
        k.call("set_color_pipeline",settings=SETTINGS)
        assert k.call("inspect_pinned_ocio_view_delivery")["ready"] is True
        res["same_size_mtime_config_tamper_and_reference_white_rejected"]=True
        # Config references forbidden even before selecting.
        external=o/"external.ocio";external.write_text(origin.decode().replace("!<ExponentWithLinearTransform> {gamma: [2.4,2.4,2.4,1], offset: [0.055,0.055,0.055,0], direction: inverse}","!<FileTransform> {src: forbidden.cube}"))
        assert external.read_bytes()!=origin
        err=reject(k,"set_pinned_ocio_view_delivery",selection=dict(selection,config_path=str(external)),reference_white_nits=100)
        assert "external FileTransform disabled" in err,err
        assert k.call("inspect_pinned_ocio_view_delivery")["ready"] is True
        # Invalid final light appears only in a late clip. Stage preserves old bytes.
        late=o/"late.tiff";float_tiff(late,[(4*WHITE,4*WHITE,4*WHITE)]*8)
        aid=k.call("import_media",path=str(late))["asset_id"]
        k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=T,duration=1/FPS)
        old=o/"prior-late.mkv";old.write_bytes(b"previous master")
        err=reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert "outside declared nominal" in err,err
        assert old.read_bytes()==b"previous master"
        fresh=o/"fresh-late.mkv";reject(k,"export_ocio_view_video",path=str(fresh),format="ffv1_16");assert not fresh.exists()
        assert not list(o.glob(".kimo-render-*"))
        res["external_dependency_and_late_out_of_range_fail_closed"]=True
        # Clear only pinned explicit view, ordinary path not altered.
        k.call("load_project",path=str(o/"pinned.kimo"))
        k.call("set_pinned_ocio_view_delivery",clear=True)
        assert k.call("inspect_pinned_ocio_view_delivery")["pinned"] is False
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-cleared.png"))
        assert raw(o/"ordinary-cleared.png")==raw(o/"ordinary-before.png")
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"ordinary.kimo"))
            k.call("render_high_bit_still",time=0,path=str(o/"baseline-ordinary.png"))
            err=reject(k,"load_project",path=str(o/"pinned.kimo"));assert "schema_version 18" in err,err
        assert raw(o/"baseline-ordinary.png")==raw(o/"ordinary-before.png")
        res["baseline_ordinary_pixels_exact_old_reader_schema18_rejects"]=True
    if a.default:
        with Kimo(str(a.default.resolve())) as k:
            k.call("load_project",path=str(o/"pinned.kimo"))
            assert k.call("inspect_pinned_ocio_view_delivery")["ready"] is False
            err=reject(k,"render_pinned_ocio_view_still",time=0,path=str(o/"default-unsupported.png"));assert "native-ocio" in err
            k.call("render_high_bit_still",time=0,path=str(o/"default-ordinary.png"))
        assert raw(o/"default-ordinary.png")==raw(o/"ordinary-before.png")
        res["default_build_loads_binding_and_only_explicit_native_route_fails"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

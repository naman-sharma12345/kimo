"""Native pinned display-linear Rec2020 to PQ proof; no external footage/config.
Requires exact official PyOpenColorIO 2.5.2, native MCP, FFmpeg and ffprobe.
Two distinct original float test-chart frames, not calibrated HDR or ACES proof.
"""
import argparse, hashlib, json, os, shutil, struct, subprocess
from pathlib import Path
import PyOpenColorIO as ocio
from mcp_client import Kimo
from hlg_reference_delivery_proof import W,H,FPS,T,WHITE,float_tiff,f32,raw,stream,reject,pq_code
assert ocio.GetVersion()=="2.5.2"
CONFIG=Path(__file__).resolve().parent.parent/"crates/kimo-core/tests/data/pinned_rec2020_display_linear.ocio"
UNIT=400.;PEAK=1000.
PATCHES=[(0.,0.,0.),(.1,.1,.1),(.18,.18,.18),(.5,.5,.5),(.25,.5,.75),(2.5,2.,1.75),(.4,1.8,.2),(2.5/.9,)*3]
MATRIX=((.6,.2,.1),(.1,.7,.1),(.05,.1,.75))
# Ordinary project itself also has its own PQ output and unrelated caller
# metadata. The view route must bypass both, not reuse source white/metadata.
MASTERING=dict(red=[.708,.292],green=[.17,.797],blue=[.131,.046],white=[.3127,.329],min_nits=.01,max_nits=600,max_cll=500,max_fall=100)
SETTINGS=dict(enabled=True,linear_resample=True,working_gamut=1,input_gamut=1,input_transfer=0,output_gamut=1,output_transfer=6,reference_white=203.,mastering=MASTERING)
DECL=dict(output_space="DisplayLinearRec2020",display_linear_unit_nits=UNIT,target_peak_nits=PEAK)
def expected(cfg,patches):
    c=ocio.Config.CreateFromStream(cfg.read_text()); c.validate()
    cpu=c.getProcessor("SceneRec2020","Reference HDR signal","Pinned linear output",ocio.TRANSFORM_DIR_FORWARD).getOptimizedCPUProcessor(ocio.OPTIMIZATION_NONE)
    row=[];max_matrix=0.
    for rgb in patches:
        rgb=[f32(v) for v in rgb]; linear=cpu.applyRGB(rgb)
        exact=[sum(a*b for a,b in zip(m,rgb)) for m in MATRIX]
        max_matrix=max(max_matrix,max(abs(a-b) for a,b in zip(linear,exact)))
        assert all(-1e-7<=v*UNIT<=PEAK+1e-4 for v in linear),linear
        out=[pq_code(max(0.,min(PEAK,v*UNIT))) for v in linear];row.extend([out]*8)
    assert max_matrix<2e-6,max_matrix
    return row*H,max_matrix
def error(actual,want):
    assert len(actual)==len(want)*8
    mx=0.
    for p,codes in zip(struct.iter_unpack("<HHHH",actual),want):
        assert p[3]==65535
        mx=max(mx,max(abs(p[i]-codes[i]*65535) for i in range(3)))
    assert mx<=1.,mx
    return mx
def no_mastering(path):
    v=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_streams","-show_frames","-of","json",str(path)]))
    tags=[s.get("side_data_type","").lower() for row in v.get("streams",[])+v.get("frames",[]) for s in row.get("side_data_list",[])]
    assert not any("mastering display" in s or "content light level" in s for s in tags),tags
    return tags
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("output",type=Path);p.add_argument("--baseline",type=Path);p.add_argument("--default",type=Path);a=p.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False);cfg=o/"view.ocio";shutil.copyfile(CONFIG,cfg)
    rotated=PATCHES[1:]+PATCHES[:1];s0=o/"source0.tiff";s1=o/"source1.tiff"
    float_tiff(s0,[tuple(v*WHITE for v in rgb) for rgb in PATCHES]);float_tiff(s1,[tuple(v*WHITE for v in rgb) for rgb in rotated]);
    wanted0,me0=expected(cfg,PATCHES);wanted1,me1=expected(cfg,rotated)
    selection=dict(config_path=str(cfg),source="SceneRec2020",display="Reference HDR signal",view="Pinned linear output",input_gamut=1,output_gamut=1,output_transfer=6)
    def pin(k,sel=selection,decl=DECL):return k.call("set_pinned_ocio_pq_view_delivery",selection=sel,reference_white_nits=203,pq_display_linear=decl)
    digest=hashlib.sha256(cfg.read_bytes()).hexdigest();res={"scope":"caller-declared physical Rec2020 display-linear result, native PQ signal only; no ACES or mastering certification","ocio_version":ocio.GetVersion(),"config_sha256":digest,"view_matrix_error_vs_analytic":max(me0,me1),"source_reference_white_nits":203.,"display_linear_unit_nits":UNIT,"target_peak_nits":PEAK}
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS);track=k.call("add_track")["track_id"]
        for source,start in [(s0,0),(s1,1/FPS)]:
            aid=k.call("import_media",path=str(source))["asset_id"];k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=start,duration=1/FPS)
        k.call("set_color_pipeline",settings=SETTINGS);k.call("save_project",path=str(o/"ordinary.kimo"));k.call("render_high_bit_still",time=0,path=str(o/"ordinary-before.png"))
        r=pin(k);b=r["selection"]["pinned_reference_binding"];assert b==dict(config_sha256=digest,reference_white_nits=203.,ocio_version="2.5.2",pq_display_linear=DECL),b
        assert r["mastering_metadata_inherited"] is False and k.call("inspect_pinned_ocio_view_delivery")["ready"]
        k.call("save_project",path=str(o/"pinned-pq.kimo"));assert json.loads((o/"pinned-pq.kimo").read_text())["kimo"]["schema_version"]==19
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-after.png"));assert raw(o/"ordinary-before.png")==raw(o/"ordinary-after.png")
        for i in range(2): k.call("render_pinned_ocio_view_still",time=i/FPS,path=str(o/f"pq{i}.png"))
        a0,a1=raw(o/"pq0.png"),raw(o/"pq1.png");assert a0!=a1 and a0!=raw(o/"ordinary-before.png")
        res["PQ16_native_max_RGB_code_error"]=max(error(a0,wanted0),error(a1,wanted1))
        k.call("export_ocio_view_video",path=str(o/"pq.mkv"),format="ffv1_16",crf=0);assert raw(o/"pq.mkv")==a0+a1
        sm=stream(o/"pq.mkv");assert (sm["pix_fmt"],sm["color_range"],sm["color_space"],sm["color_transfer"],sm["color_primaries"],sm["nb_read_frames"])==("gbrp16le","pc","gbr","smpte2084","bt2020","2"),sm
        res["FFV1_RGB16_exact_still_master"]=True;res["FFV1_stream"]=sm
        k.call("export_ocio_view_video",path=str(o/"pq.mp4"),format="hevc10",crf=0);sh=stream(o/"pq.mp4")
        assert (sh["pix_fmt"],sh["color_range"],sh["color_space"],sh["color_transfer"],sh["color_primaries"],sh["nb_read_frames"])==("yuv420p10le","tv","bt2020nc","smpte2084","bt2020","2"),sh
        res["HEVC10_stream"]=sh;res["ordinary_mastering_metadata_not_inherited"]=True;res["actual_video_side_data_types"]=no_mastering(o/"pq.mp4")
        yuv=raw(o/"pq.mp4","yuv420p10le",1);off=24*W+44;code=struct.unpack_from("<H",yuv,off*2)[0];y=64+876*sum(v*w for v,w in zip(wanted0[off],[.2627,.6780,.0593]));assert abs(code-y)<=5,(code,y)
        res["HEVC10_limited_Y_code_error"]=abs(code-y)
        k.call("load_project",path=str(o/"pinned-pq.kimo"));k.call("render_pinned_ocio_view_still",time=0,path=str(o/"reopened.png"));assert raw(o/"reopened.png")==a0
        old=o/"prior.mkv";old.write_bytes(b"previous master");before=cfg.read_bytes();st=cfg.stat();changed=before.replace(b"matrix: [0.6,",b"matrix: [0.5,");assert changed!=before and len(changed)==len(before)
        cfg.write_bytes(changed);os.utime(cfg,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:
            assert not k.call("inspect_pinned_ocio_view_delivery")["ready"]
            assert "config bytes changed" in reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert old.read_bytes()==b"previous master"
        finally:cfg.write_bytes(before)
        k.call("set_color_pipeline",settings=dict(SETTINGS,reference_white=204.));assert not k.call("inspect_pinned_ocio_view_delivery")["ready"]
        k.call("set_color_pipeline",settings=SETTINGS);assert k.call("inspect_pinned_ocio_view_delivery")["ready"]
        wrong=o/"encoded-destination.ocio";wrong.write_text(before.decode().replace("encoding: display-linear","encoding: display-linear\n    from_display_reference: !<ExponentTransform> {value: [2,2,2,1]}"))
        reject(k,"set_pinned_ocio_pq_view_delivery",selection=dict(selection,config_path=str(wrong)),reference_white_nits=203,pq_display_linear=DECL)
        reject(k,"set_pinned_ocio_pq_view_delivery",selection=dict(selection,output_transfer=7),reference_white_nits=203,pq_display_linear=DECL)
        assert k.call("inspect_pinned_ocio_view_delivery")["ready"]
        late=o/"late.tiff";float_tiff(late,[(4*WHITE,4*WHITE,4*WHITE)]*8);aid=k.call("import_media",path=str(late))["asset_id"];k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=T,duration=1/FPS)
        assert "outside declared peak" in reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert old.read_bytes()==b"previous master"
        fresh=o/"fresh.mkv";reject(k,"export_ocio_view_video",path=str(fresh),format="ffv1_16");assert not fresh.exists()
        oldstill=o/"prior.png";oldstill.write_bytes(b"prior still");reject(k,"render_pinned_ocio_view_still",path=str(oldstill),time=T);assert oldstill.read_bytes()==b"prior still"
        assert not list(o.glob(".kimo-render-*"));res["stale_config_white_wrong_destination_HLG_and_excess_peak_refused_atomically"]=True
        k.call("load_project",path=str(o/"pinned-pq.kimo"));k.call("set_pinned_ocio_view_delivery",clear=True);assert not k.call("inspect_pinned_ocio_view_delivery")["pinned"]
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-cleared.png"));assert raw(o/"ordinary-cleared.png")==raw(o/"ordinary-before.png")
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"ordinary.kimo"));k.call("render_high_bit_still",time=0,path=str(o/"baseline-ordinary.png"));assert raw(o/"baseline-ordinary.png")==raw(o/"ordinary-before.png")
            assert "schema_version 19" in reject(k,"load_project",path=str(o/"pinned-pq.kimo"))
        res["baseline_ordinary_exact_schema18_reader_rejects_PQ19"]=True
    if a.default:
        with Kimo(str(a.default.resolve())) as k:
            k.call("load_project",path=str(o/"pinned-pq.kimo"));assert not k.call("inspect_pinned_ocio_view_delivery")["ready"]
            assert "native-ocio" in reject(k,"render_pinned_ocio_view_still",path=str(o/"unavailable.png"),time=0)
            assert not (o/"unavailable.png").exists();k.call("render_high_bit_still",time=0,path=str(o/"default-ordinary.png"));assert raw(o/"default-ordinary.png")==raw(o/"ordinary-before.png")
        res["default_schema19_loads_but_explicit_PQ_view_fails_closed"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

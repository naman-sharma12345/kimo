"""Native nominal pinned Rec2020 display-linear → reference HLG proof.
One forward pinned OCIO view, inverse BT.2100 reference OOTF then OETF.
Independent official PyOpenColorIO2.5.2 + BT.2100-3 Table5 equations.
No external media, no calibrated HDR appearance or extended HLG headroom claim.
"""
import argparse,hashlib,json,math,os,shutil,struct
from pathlib import Path
import PyOpenColorIO as ocio
from mcp_client import Kimo
from hlg_reference_delivery_proof import W,H,FPS,T,WHITE,float_tiff,f32,raw,stream,reject
from pinned_ocio_pq_proof import CONFIG,MATRIX,SETTINGS,no_mastering
assert ocio.GetVersion()=="2.5.2"
PRIMARY_PEAK=1000.;PRIMARY_UNIT=400.;ALT_PEAK=600.;ALT_UNIT=240.
A=.17883277;B=1-4*A;C=.5-A*math.log(4*A)
LUMA=(.2627,.6780,.0593)
def patches(unit):return [(0.,)*3,(.1/.9,)*3,(203./unit/.9,)*3,(.5/.9,)*3,(.25,.5,.75),(.4,1.8,.2),(2.5,2.,1.75),(2.5/.9,)*3]
def gamma(peak):return 1.2+.42*math.log10(peak/1000.)
def encode_hlg(nits,peak):
    # ITU-R BT.2100-3 Table 5, Notes 5f and 5i; zero-black reference.
    d=[v/peak for v in nits];assert all(-1e-7<=v<=1+1e-7 for v in d),d;d=[max(0.,min(1.,v)) for v in d]
    y=sum(x*w for x,w in zip(d,LUMA));scene=[v*y**((1-gamma(peak))/gamma(peak)) for v in d] if y else [0.]*3
    assert all(0<=v<=1.+1e-7 for v in scene),scene;scene=[min(1.,v) for v in scene]
    return [math.sqrt(3*v) if v<=1/12 else A*math.log(12*v-B)+C for v in scene]
def expected(cfg,ps,unit,peak):
    c=ocio.Config.CreateFromStream(cfg.read_text());c.validate();cpu=c.getProcessor("SceneRec2020","Reference HDR signal","Pinned linear output",ocio.TRANSFORM_DIR_FORWARD).getOptimizedCPUProcessor(ocio.OPTIMIZATION_NONE)
    row=[];max_linear=0.
    for rgb in ps:
        rgb=[f32(v) for v in rgb];exact=[sum(x*w for x,w in zip(rgb,r)) for r in MATRIX];light=cpu.applyRGB(rgb)
        max_linear=max(max_linear,max(abs(a-b) for a,b in zip(light,exact)));row.extend([encode_hlg([v*unit for v in light],peak)]*8)
    assert max_linear<2e-6,max_linear
    return row*H,max_linear
def code_error(data,expected):
    assert len(data)==len(expected)*8;mx=0.
    for p,v in zip(struct.iter_unpack("<HHHH",data),expected):
        assert p[3]==65535;mx=max(mx,max(abs(p[i]-v[i]*65535) for i in range(3)))
    assert mx<=1.,mx;return mx
def decl(unit,peak):return dict(output_space="DisplayLinearRec2020",display_linear_unit_nits=unit,target_peak_nits=peak)
def chart(path,values):float_tiff(path,[tuple(v*WHITE for v in rgb) for rgb in values])
def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument("binary",type=Path);parser.add_argument("output",type=Path);parser.add_argument("--baseline",type=Path);parser.add_argument("--default",type=Path);a=parser.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False);cfg=o/"view.ocio";shutil.copyfile(CONFIG,cfg);p0=patches(PRIMARY_UNIT);p1=p0[1:]+p0[:1];palt=patches(ALT_UNIT)
    s0=o/"source0.tiff";s1=o/"source1.tiff";salt=o/"source-alt.tiff";chart(s0,p0);chart(s1,p1);chart(salt,palt)
    e0,m0=expected(cfg,p0,PRIMARY_UNIT,PRIMARY_PEAK);e1,m1=expected(cfg,p1,PRIMARY_UNIT,PRIMARY_PEAK);ea,ma=expected(cfg,palt,ALT_UNIT,ALT_PEAK)
    # Representative 203-nit achromatic swatches at two distinct peaks.
    assert abs(e0[16][0]-0.7498773646321735)<2e-6 and abs(ea[16][0]-0.817526928903455)<2e-6
    sel=dict(config_path=str(cfg),source="SceneRec2020",display="Reference HDR signal",view="Pinned linear output",input_gamut=1,output_gamut=1,output_transfer=7)
    digest=hashlib.sha256(cfg.read_bytes()).hexdigest();res=dict(scope="strict nominal reference HLG signal, caller-declared display reference, no calibrated playback or headroom support",ocio_version=ocio.GetVersion(),config_sha256=digest,source_reference_white_nits=203.,primary_target_peak_nits=PRIMARY_PEAK,primary_display_unit_nits=PRIMARY_UNIT,alternate_target_peak_nits=ALT_PEAK,alternate_display_unit_nits=ALT_UNIT,alternate_system_gamma=gamma(ALT_PEAK),neutral203_nits_primary_HLG_code=e0[16][0],neutral203_nits_alternate_HLG_code=ea[16][0],matrix_error=max(m0,m1,ma))
    def pin(k,unit=PRIMARY_UNIT,peak=PRIMARY_PEAK,selection=sel):return k.call("set_pinned_ocio_hlg_view_delivery",selection=selection,reference_white_nits=203,hlg_display_linear=decl(unit,peak))
    def add(k,track,source,start):
        aid=k.call("import_media",path=str(source))["asset_id"];return k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=start,duration=1/FPS)["clip_id"]
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS);track=k.call("add_track")["track_id"];add(k,track,s0,0);add(k,track,s1,1/FPS)
        k.call("set_color_pipeline",settings=SETTINGS);k.call("save_project",path=str(o/"ordinary.kimo"));k.call("render_high_bit_still",time=0,path=str(o/"ordinary-before.png"))
        r=pin(k);assert r["selection"]["pinned_reference_binding"]==dict(config_sha256=digest,reference_white_nits=203.,ocio_version="2.5.2",hlg_display_linear=decl(PRIMARY_UNIT,PRIMARY_PEAK));assert r["mastering_metadata_inherited"] is False
        k.call("save_project",path=str(o/"pinned-hlg.kimo"));assert json.loads((o/"pinned-hlg.kimo").read_text())["kimo"]["schema_version"]==21
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-after.png"));assert raw(o/"ordinary-after.png")==raw(o/"ordinary-before.png")
        for i in range(2):
            r=k.call("render_pinned_ocio_view_still",time=i/FPS,path=str(o/f"hlg{i}.png"));h=r["delivery"]["hlg_reference_display"];assert h["peak_nits"]==PRIMARY_PEAK and h["reference_white_nits"]==PRIMARY_UNIT and h["black_nits"]==0 and h["system_gamma"]==1.2
        f0,f1=raw(o/"hlg0.png"),raw(o/"hlg1.png");assert f0!=f1 and f0!=raw(o/"ordinary-before.png");res["HLG16_primary_max_code_error"]=max(code_error(f0,e0),code_error(f1,e1))
        k.call("export_ocio_view_video",path=str(o/"hlg.mkv"),format="ffv1_16",crf=0);assert raw(o/"hlg.mkv")==f0+f1
        fm=stream(o/"hlg.mkv");assert (fm["pix_fmt"],fm["color_range"],fm["color_space"],fm["color_transfer"],fm["color_primaries"],fm["nb_read_frames"])==("gbrp16le","pc","gbr","arib-std-b67","bt2020","2"),fm
        res["FFV1_RGB16_exact_still_master"]=True;res["FFV1_stream"]=fm
        k.call("export_ocio_view_video",path=str(o/"hlg.mp4"),format="hevc10",crf=0);hm=stream(o/"hlg.mp4");assert (hm["pix_fmt"],hm["color_range"],hm["color_space"],hm["color_transfer"],hm["color_primaries"],hm["nb_read_frames"])==("yuv420p10le","tv","bt2020nc","arib-std-b67","bt2020","2"),hm
        res["HEVC10_stream"]=hm;res["actual_video_side_data_types"]=no_mastering(o/"hlg.mp4");res["ordinary_mastering_metadata_not_inherited"]=True
        yuv=raw(o/"hlg.mp4","yuv420p10le",1);off=24*W+44;code=struct.unpack_from("<H",yuv,off*2)[0];want=64+876*sum(x*w for x,w in zip(e0[off],LUMA));assert abs(want-code)<=5,(want,code);res["HEVC10_limited_Y_code_error"]=abs(want-code)
        # Different display peak & unit, same physical diffuse white swatch.
        add(k,track,salt,T);pin(k,ALT_UNIT,ALT_PEAK);r=k.call("render_pinned_ocio_view_still",time=T,path=str(o/"hlg-alt.png"));h=r["delivery"]["hlg_reference_display"];assert h["reference_white_nits"]==ALT_UNIT and h["peak_nits"]==ALT_PEAK and abs(h["system_gamma"]-gamma(ALT_PEAK))<1e-12
        res["HLG16_alternate_peak_max_code_error"]=code_error(raw(o/"hlg-alt.png"),ea)
        k.call("load_project",path=str(o/"pinned-hlg.kimo"));k.call("render_pinned_ocio_view_still",time=0,path=str(o/"reopened.png"));assert raw(o/"reopened.png")==f0
        old=o/"prior.mkv";old.write_bytes(b"prior completed master");before=cfg.read_bytes();st=cfg.stat();changed=before.replace(b"matrix: [0.6,",b"matrix: [0.5,");assert len(changed)==len(before) and changed!=before
        cfg.write_bytes(changed);os.utime(cfg,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:
            assert not k.call("inspect_pinned_ocio_view_delivery")["ready"];assert "config bytes changed" in reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert old.read_bytes()==b"prior completed master"
        finally:cfg.write_bytes(before)
        k.call("set_color_pipeline",settings=dict(SETTINGS,reference_white=204.));assert not k.call("inspect_pinned_ocio_view_delivery")["ready"];k.call("set_color_pipeline",settings=SETTINGS);assert k.call("inspect_pinned_ocio_view_delivery")["ready"]
        encoded=o/"encoded-destination.ocio";encoded.write_text(before.decode().replace("encoding: display-linear","encoding: display-linear\n    from_display_reference: !<ExponentTransform> {value: [2,2,2,1]}"))
        reject(k,"set_pinned_ocio_hlg_view_delivery",selection=dict(sel,config_path=str(encoded)),reference_white_nits=203,hlg_display_linear=decl(PRIMARY_UNIT,PRIMARY_PEAK))
        reject(k,"set_pinned_ocio_hlg_view_delivery",selection=dict(sel,output_transfer=6),reference_white_nits=203,hlg_display_linear=decl(PRIMARY_UNIT,PRIMARY_PEAK))
        assert k.call("inspect_pinned_ocio_view_delivery")["ready"]
        # HLG inverse scene capacity is stricter than RGB display peak alone.
        sat=o/"sat.tiff";chart(sat,[(.98*(PRIMARY_PEAK/PRIMARY_UNIT)/.6,0.,0.)]*8);sid=add(k,track,sat,T)
        msg=reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert "inverse OOTF exceeds nominal scene" in msg,msg;assert old.read_bytes()==b"prior completed master"
        fresh=o/"fresh.mkv";reject(k,"export_ocio_view_video",path=str(fresh),format="ffv1_16");assert not fresh.exists()
        oldstill=o/"prior.png";oldstill.write_bytes(b"prior still");msg=reject(k,"render_pinned_ocio_view_still",path=str(oldstill),time=T);assert "inverse OOTF exceeds nominal scene" in msg,msg;assert oldstill.read_bytes()==b"prior still"
        k.call("load_project",path=str(o/"pinned-hlg.kimo"));over=o/"overpeak.tiff";chart(over,[(4.,4.,4.)]*8);add(k,track,over,T)
        msg=reject(k,"export_ocio_view_video",path=str(old),format="ffv1_16");assert "within target peak" in msg,msg;assert old.read_bytes()==b"prior completed master";assert not list(o.glob(".kimo-render-*"))
        res["stale_config_white_wrong_destination_PQ_overpeak_and_saturated_inverse_OOTF_refused_atomically"]=True
        k.call("load_project",path=str(o/"pinned-hlg.kimo"));k.call("set_pinned_ocio_view_delivery",clear=True);assert not k.call("inspect_pinned_ocio_view_delivery")["pinned"];k.call("render_high_bit_still",time=0,path=str(o/"ordinary-cleared.png"));assert raw(o/"ordinary-cleared.png")==raw(o/"ordinary-before.png")
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"ordinary.kimo"));k.call("render_high_bit_still",time=0,path=str(o/"baseline-ordinary.png"));assert raw(o/"baseline-ordinary.png")==raw(o/"ordinary-before.png");assert "schema_version 21" in reject(k,"load_project",path=str(o/"pinned-hlg.kimo"))
        res["baseline_ordinary_exact_schema20_reader_rejects_HLG21"]=True
    if a.default:
        with Kimo(str(a.default.resolve())) as k:
            k.call("load_project",path=str(o/"pinned-hlg.kimo"));assert not k.call("inspect_pinned_ocio_view_delivery")["ready"];assert "native-ocio" in reject(k,"render_pinned_ocio_view_still",path=str(o/"unavailable.png"),time=0);assert not (o/"unavailable.png").exists();k.call("render_high_bit_still",time=0,path=str(o/"default-ordinary.png"));assert raw(o/"default-ordinary.png")==raw(o/"ordinary-before.png")
        res["default_schema21_loads_but_explicit_HLG_view_fails_closed"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

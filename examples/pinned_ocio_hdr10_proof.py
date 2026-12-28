"""Explicit static metadata on pinned PQ output; independent actual file proof.
Original numerical float charts and a non-musical deterministic PCM pulse.
No calibration, inferred HDR mastering or measured MaxCLL/FALL claim.
"""
import argparse,hashlib,json,os,shutil,struct,subprocess,wave
from fractions import Fraction
from pathlib import Path
from mcp_client import Kimo
from hlg_reference_delivery_proof import W,H,FPS,T,WHITE,float_tiff,raw,stream,reject
from pinned_ocio_pq_proof import CONFIG,PATCHES,SETTINGS,DECL,expected,error,no_mastering
from pinned_ocio_hlg_proof import decl as hlg_decl
META=dict(red=[.68,.32],green=[.265,.69],blue=[.15,.06],white=[.3127,.329],min_nits=.005,max_nits=1000.,max_cll=1000,max_fall=400)
def actual_file(path):
    v=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-show_frames","-select_streams","v:0","-of","json",str(path)]))
    frames=v["frames"];assert len(frames)==2,len(frames)
    tags=dict(width=W,height=H,pix_fmt="yuv420p10le",color_primaries="bt2020",color_transfer="smpte2084",color_space="bt2020nc",color_range="tv")
    for f in frames:
        assert all(f.get(k)==value for k,value in tags.items()),f
    side=frames[0]["side_data_list"];m=[s for s in side if s["side_data_type"]=="Mastering display metadata"];c=[s for s in side if s["side_data_type"]=="Content light level metadata"]
    assert len(m)==1 and len(c)==1,side;m=m[0];c=c[0]
    # Use exact rational values from an independent complete decode of the
    # two-frame fixture, not the engine's reported expected metadata.
    for key,want in [("red_x","0.68"),("red_y","0.32"),("green_x",".265"),("green_y",".69"),("blue_x",".15"),("blue_y",".06"),("white_point_x",".3127"),("white_point_y",".329"),("min_luminance",".005"),("max_luminance","1000")]:
        assert Fraction(m[key])==Fraction(want),(key,m[key],want)
    assert c["max_content"]==1000 and c["max_average"]==400,c
    return dict(mastering_display=m,content_light=c,decoded_frames=len(frames),first_decoded_frame_tags=tags)
def snapshot(k,path):
    k.call("save_project",path=str(path));return json.loads(path.read_text())
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("output",type=Path);p.add_argument("--baseline",type=Path);p.add_argument("--default",type=Path);a=p.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False);cfg=o/"view.ocio";shutil.copyfile(CONFIG,cfg)
    s0=o/"source0.tiff";s1=o/"source1.tiff";float_tiff(s0,[tuple(v*WHITE for v in rgb) for rgb in PATCHES]);float_tiff(s1,[tuple(v*WHITE for v in rgb) for rgb in PATCHES[1:]+PATCHES[:1]])
    wanted0,_=expected(cfg,PATCHES);wanted1,_=expected(cfg,PATCHES[1:]+PATCHES[:1])
    # A deterministic non-musical test pulse ensures real AAC mux occurs.
    sound=o/"test-pulse.wav"
    with wave.open(str(sound),"wb") as f:
        f.setnchannels(1);f.setsampwidth(2);f.setframerate(48000);f.writeframes(b"".join(struct.pack("<h",5000 if 600<=i<880 else -3000 if 1800<=i<1920 else 0) for i in range(round(T*48000))))
    sel=dict(config_path=str(cfg),source="SceneRec2020",display="Reference HDR signal",view="Pinned linear output",input_gamut=1,output_gamut=1,output_transfer=6)
    res=dict(scope="caller-declared static metadata signaling verified on actual two-frame native PQ HEVC MP4 after AAC mux, not measured light levels or display certification",source_config_sha256=hashlib.sha256(cfg.read_bytes()).hexdigest(),caller_declared_mastering=META)
    def pin(k):return k.call("set_pinned_ocio_pq_view_delivery",selection=sel,reference_white_nits=203,pq_display_linear=DECL)
    def export(k,out,meta=META,**kw):return k.call("export_pinned_ocio_pq_hdr10",path=str(out),metadata=meta,crf=0,**kw)
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS);track=k.call("add_track")["track_id"]
        for i,source in enumerate((s0,s1)):
            aid=k.call("import_media",path=str(source))["asset_id"];k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=i/FPS,duration=1/FPS)
        aid=k.call("import_media",path=str(sound))["asset_id"];k.call("add_audio_clip",asset_id=aid,start=0,duration=T)
        k.call("set_color_pipeline",settings=SETTINGS);k.call("render_high_bit_still",time=0,path=str(o/"ordinary-before.png"))
        old=o/"existing.mp4";old.write_bytes(b"completed previous master");msg=reject(k,"export_pinned_ocio_pq_hdr10",path=str(old),metadata=META);assert "pinned PQ" in msg and old.read_bytes()==b"completed previous master"
        pin(k);before=snapshot(k,o/"pinned-pq.kimo");assert before["kimo"]["schema_version"]==19
        for i in range(2):k.call("render_pinned_ocio_view_still",time=i/FPS,path=str(o/f"pq{i}.png"))
        assert max(error(raw(o/"pq0.png"),wanted0),error(raw(o/"pq1.png"),wanted1))<=1
        r=export(k,o/"declared-hdr10.mp4");assert r["mastering_metadata_inherited"] is False and r["configured_project_output_applied"] is False
        sh=stream(o/"declared-hdr10.mp4");assert (sh["pix_fmt"],sh["color_range"],sh["color_space"],sh["color_transfer"],sh["color_primaries"],sh["nb_read_frames"])==("yuv420p10le","tv","bt2020nc","smpte2084","bt2020","2"),sh
        observed=actual_file(o/"declared-hdr10.mp4");assert r["verified_signaling"]["first_decoded_frame"]=={k:observed[k] for k in ("mastering_display","content_light")},r
        assert r["verified_signaling"]["first_decoded_frame_tags"]==observed["first_decoded_frame_tags"],r
        audio=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","a:0","-show_entries","stream=codec_name,sample_rate,channels","-of","json",str(o/"declared-hdr10.mp4")]))["streams"]
        assert audio and audio[0]["codec_name"]=="aac" and audio[0]["sample_rate"]=="48000",audio
        res.update(actual_video_stream=sh,actual_audio_stream=audio,actual_postmux_sei=observed,native_verified_signaling=r["verified_signaling"])
        # The declaration is not persisted into ordinary or pinned defaults.
        after=snapshot(k,o/"after-export.kimo");assert after["color_pipeline"]==before["color_pipeline"] and after["ocio_view_delivery"]==before["ocio_view_delivery"] and after["kimo"]["schema_version"]==19
        k.call("render_high_bit_still",time=0,path=str(o/"ordinary-after.png"));assert raw(o/"ordinary-before.png")==raw(o/"ordinary-after.png")
        k.call("export_ocio_view_video",path=str(o/"metadata-free.mp4"),format="hevc10",crf=0);assert not any("mastering display" in x or "content light level" in x for x in no_mastering(o/"metadata-free.mp4"));res["old_pinned_export_metadata_free"]=True
        # Invalid declaration, wrong target peak/format and exact quantization.
        for meta,key in [(dict(META,max_nits=999),"target peak"),(dict(META,red=[.680011,.319997]),"quantization"),(dict(META,max_fall=0),"nonzero"),(dict(META,max_fall=1001),"luminance")]:
            msg=reject(k,"export_pinned_ocio_pq_hdr10",path=str(old),metadata=meta);assert key in msg,msg;assert old.read_bytes()==b"completed previous master"
        reject(k,"export_pinned_ocio_pq_hdr10",path=str(o/"invalid.mkv"),metadata=META);assert not (o/"invalid.mkv").exists()
        reject(k,"export_pinned_ocio_pq_hdr10",path=str(old),metadata=META,format="ffv1_16");assert old.read_bytes()==b"completed previous master"
        hsel=dict(sel,output_transfer=7);k.call("set_pinned_ocio_hlg_view_delivery",selection=hsel,reference_white_nits=203,hlg_display_linear=hlg_decl(400.,1000.));msg=reject(k,"export_pinned_ocio_pq_hdr10",path=str(old),metadata=META);assert "pinned PQ" in msg and old.read_bytes()==b"completed previous master";pin(k)
        cfg_bytes=cfg.read_bytes();cfg_st=cfg.stat();changed=cfg_bytes.replace(b"matrix: [0.6,",b"matrix: [0.5,");assert changed!=cfg_bytes and len(changed)==len(cfg_bytes)
        cfg.write_bytes(changed);os.utime(cfg,ns=(cfg_st.st_atime_ns,cfg_st.st_mtime_ns))
        try:
            msg=reject(k,"export_pinned_ocio_pq_hdr10",path=str(old),metadata=META);assert "config bytes changed" in msg and old.read_bytes()==b"completed previous master"
        finally:cfg.write_bytes(cfg_bytes)
        # A valid first frame plus invalid late output proves staging survives
        # producer failure, while the Rust unit explicitly injects bad SEI.
        invalid=o/"overpeak.tiff";float_tiff(invalid,[(4.*WHITE,)*3]*8);aid=k.call("import_media",path=str(invalid))["asset_id"];k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=T,duration=1/FPS)
        msg=reject(k,"export_pinned_ocio_pq_hdr10",path=str(old),metadata=META);assert "outside declared peak" in msg,msg;assert old.read_bytes()==b"completed previous master"
        fresh=o/"fresh.mp4";reject(k,"export_pinned_ocio_pq_hdr10",path=str(fresh),metadata=META);assert not fresh.exists();assert not list(o.glob(".kimo-render-*"))
        res["invalid_declarations_stale_pin_late_frame_and_HLG_refused_without_replacing_output"]=True
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"pinned-pq.kimo"));k.call("render_pinned_ocio_view_still",time=0,path=str(o/"baseline-pq0.png"));assert raw(o/"baseline-pq0.png")==raw(o/"pq0.png")
        res["old_native_reader_and_PQ_still_exact"]=True
    if a.default:
        with Kimo(str(a.default.resolve())) as k:
            k.call("load_project",path=str(o/"pinned-pq.kimo"));assert "native-ocio" in reject(k,"export_pinned_ocio_pq_hdr10",path=str(o/"unavailable.mp4"),metadata=META);assert not (o/"unavailable.mp4").exists()
        res["default_reader_loads_unchanged_schema19_but_refuses_native_export"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

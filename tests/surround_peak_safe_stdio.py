"""One crop-invariant, never-boosting 5.1 true-peak delivery gain, original technical PCM."""
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import tempfile

from surround_master_stdio import Kimo, ROOT, refused, check_media
from surround_delivery_stdio import ffmpeg_meter, decode
from surround_native_src_stdio import wave
from surround_float_master_stdio import read

SR=48000
BASE=1<<23
F=25
CEILING=-3.
# ITU-R BS.1770 Annex 2 example (48k -> 192k) integer coefficient bank.
# Independent exhaustive contiguous-subwindow oracle below operates on
# signed native PCM integers, not the engine's prefix-sum implementation.
PHASES=[
    [14,90,-161,272,-487,1125,7964,-838,390,-218,122,-68],
    [-239,240,-424,730,-1364,3810,6388,-1641,832,-477,271,-155],
    [-155,271,-477,832,-1641,6388,3810,-1364,730,-424,240,-239],
    [-68,122,-218,390,-838,7964,1125,-487,272,-161,90,14]]
Q=round(.69*BASE)

def signal(i):
    a=Q if i%4<2 else -Q
    return a,-a,a//2,-(a//2),a//4,-(a//4)

def fixture(path,frames=SR):
    raw=b"".join(word.to_bytes(3,"little",signed=True) for i in range(frames) for word in signal(i))
    wave(path,SR,raw)
    return raw

def oracle(frames):
    # Signal's four-sample period + complete actual zero-padded file edges.
    # Unique 12-wide windows are every possible arrangement of the native
    # samples a causal phase can see. Exhaustively enumerate every
    # contiguous cropped support, including 1..12 samples.
    values=[signal(i) for i in range(frames)]
    padded=[(0,)*6]*11+values+[(0,)*6]*11
    windows={tuple(padded[i:i+12][::-1]) for i in range(len(padded)-11)}
    full=bound=Q*8192
    for w in windows:
        for row in PHASES:
            for ch in range(6):
                terms=[row[j]*w[j][ch] for j in range(12)]
                full=max(full,abs(sum(terms)))
                for l in range(12):
                    for r in range(l+1,13):
                        bound=max(bound,abs(sum(terms[l:r])))
    to_db=lambda v:20*math.log10(v/(BASE*8192))
    return to_db(full),to_db(bound)

def proof(k,d):
    c=k.call
    src=d/"original-inter-sample.wav"
    raw=fixture(src)
    original=src.read_bytes()
    c("new_project",width=64,height=64,fps=25)
    asset=c("import_media",path=str(src))["asset_id"]
    c("pin_original_media",asset_ids=[asset])
    track=c("add_audio_clip",asset_id=asset,start=0,duration=1)["track_id"]
    graph={"routes":[{"track_id":track,"source":"native_5_1"}],"limiter_ceiling_db":CEILING}
    c("set_surround_mix",graph=graph)
    saved=c("get_project")
    saved_graph=c("inspect_surround_mix")["graph"]
    save=d/"master.kimo";c("save_project",path=str(save))
    old=d/"prior-master.wav";old.write_bytes(b"previous")
    prior=old.read_bytes()
    # Every integer sample is already below -3 dBFS, but the intersample
    # reconstruction isn't. The old linked limiter cannot satisfy -3 dBTP.
    baseline=d/"ordinary-sample-limited.wav"
    b=c("export_surround_master",path=str(baseline),delivery={"mode":"analyze"})
    assert decode(baseline)==raw
    m=b["delivery"]["measurements"]
    assert m["sample_peak_dbfs"]<CEILING and m["true_peak_dbtp"]>CEILING+2.
    refused(lambda:c("export_surround_master",path=str(old),overwrite=True,delivery={"mode":"verify","max_true_peak_dbtp":CEILING}),"target not met")
    assert old.read_bytes()==prior
    contract={"mode":"peak_safe","max_true_peak_dbtp":CEILING}
    want_raw,want_all=oracle(SR)
    assert want_all > want_raw+0.5
    def safe(name,kind="pcm",**opts):
        path=d/(name+".wav")
        tool="export_surround_master" if kind=="pcm" else "export_surround_float_master"
        result=c(tool,path=str(path),delivery=contract,**opts)
        samples=decode(path) if kind=="pcm" else read(path)[0]
        report=result["delivery"]
        safe_info=report["peak_safe"];gain=safe_info["common_gain"]
        assert report["target_met"] and report["gain_db"]==safe_info["gain_db"]
        assert 0<gain<1 and safe_info["programme_sample_frames"]==SR
        assert abs(safe_info["raw_programme_true_peak_dbtp"]-want_raw)<1e-10
        assert abs(safe_info["raw_all_crops_bound_dbtp"]-want_all)<1e-10
        assert safe_info["pcm_sha256"]==hashlib.sha256(samples).hexdigest()
        assert report["measurements"]["true_peak_dbtp"]<=CEILING
        assert abs(20*math.log10(gain)-report["gain_db"])<1e-12
        return path,samples,gain,report
    p,pcm,g,r=safe("peak-safe")
    def q(v):
        x=v*g
        return math.floor(x+.5) if x>=0 else math.ceil(x-.5)
    expect=b"".join(q(v).to_bytes(3,"little",signed=True) for i in range(SR) for v in signal(i))
    check_media(p,expect,SR);assert pcm==expect
    _,cut,cg,cr=safe("peak-safe-crop",start_frame=7,end_frame=16)
    assert cg==g and cut==pcm[7*1920*18:16*1920*18]
    _,f,gf,fr=safe("peak-safe-float","float")
    assert gf==g
    floats=b"".join(struct.pack("<6f",*[v/BASE*g for v in signal(i)]) for i in range(SR))
    assert f==floats
    _,fc,fg,_=safe("peak-safe-float-crop","float",start_frame=7,end_frame=16)
    assert fg==g and fc==f[7*1920*24:16*1920*24]
    ff_lufs,ff_peak=ffmpeg_meter(p)
    assert ff_peak<=CEILING and r["measurements"]["true_peak_dbtp"]<=CEILING
    # No loudness normalization, implicit ceiling, or >96 dB correction.
    for bad,why in [({"mode":"peak_safe"},"explicit max_true_peak_dbtp"),
                    ({"mode":"peak_safe","max_true_peak_dbtp":CEILING,"target_lufs":-23},"no target_lufs")]:
        refused(lambda:c("export_surround_master",path=str(old),overwrite=True,delivery=bad),why)
        assert old.read_bytes()==prior
    c("set_surround_mix",graph={"routes":[{"track_id":track,"source":"native_5_1"}],"master":{"gain":{"db":-24}}})
    quiet=d/"quiet.wav"
    result=c("export_surround_master",path=str(quiet),delivery=contract)
    assert result["delivery"]["peak_safe"]["common_gain"]==1. and result["delivery"]["gain_db"]==0.
    assert src.read_bytes()==original

    # The main adversarial fixture passed the sample limiter unchanged.
    # Separately exercise real linked lookahead/release history: a loud block
    # immediately before/across the crop boundary drives the authored limiter.
    # The full-programme peak-safe scalar must remain identical when cropping.
    moving=d/"stateful-limiter.wav"
    varying=b"".join(round(v* (1.4 if 5*1920 <= i < 11*1920 else .2)).to_bytes(3,"little",signed=True)
                     for i in range(SR) for v in signal(i))
    wave(moving,SR,varying)
    c("new_project",width=64,height=64,fps=25)
    aid=c("import_media",path=str(moving))["asset_id"]
    tid=c("add_audio_clip",asset_id=aid,start=0,duration=1)["track_id"]
    c("set_surround_mix",graph={"routes":[{"track_id":tid,"source":"native_5_1"}],"limiter_ceiling_db":-6})
    limit_contract={"mode":"peak_safe","max_true_peak_dbtp":-12}
    lm=d/"limited-full.wav";lc=d/"limited-crop.wav"
    lr=c("export_surround_float_master",path=str(lm),delivery=limit_contract)
    lcr=c("export_surround_float_master",path=str(lc),delivery=limit_contract,start_frame=7,end_frame=14)
    ld=read(lm)[0];cd=read(lc)[0]
    assert cd==ld[7*1920*24:14*1920*24]
    assert lr["delivery"]["peak_safe"]["common_gain"]==lcr["delivery"]["peak_safe"]["common_gain"] < 1.
    assert lr["delivery"]["measurements"]["true_peak_dbtp"]<=-12
    assert lcr["delivery"]["measurements"]["true_peak_dbtp"]<=-12

    # A real finite IEEE FLOAT32 source that would require >96 dB of common
    # attenuation is not silently clipped or published.
    huge=d/"huge-finite.wav"
    data=struct.pack("<6f",1e7,-1e7,0.,0.,0.,0.)*SR
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,6,SR,SR*24,24,32,22,32,0x60f,
                    bytes.fromhex("0300000000001000800000aa00389b71"))
    body=b"WAVEfmt "+struct.pack("<I",40)+fmt+b"fact"+struct.pack("<II",4,SR)+b"data"+struct.pack("<I",len(data))+data
    huge.write_bytes(b"RIFF"+struct.pack("<I",len(body))+body)
    c("new_project",width=64,height=64,fps=25)
    aid=c("import_media",path=str(huge))["asset_id"]
    c("pin_original_media",asset_ids=[aid])
    tid=c("add_audio_clip",asset_id=aid,start=0,duration=1)["track_id"]
    c("set_surround_mix",graph={"routes":[{"track_id":tid,"source":"native_5_1","pitch_conform":True}]})
    refused(lambda:c("export_surround_master",path=str(old),overwrite=True,delivery=contract),"more than 96 dB")
    assert old.read_bytes()==prior

    # Save/reload of the unchanged input graph and exact asset pin.
    c("load_project",path=str(save))
    assert c("inspect_surround_mix")["graph"]==saved_graph
    _,reloaded,gg,_=safe("reloaded")
    assert gg==g and reloaded==pcm
    print(json.dumps({"baseline_peak_dbfs":m["sample_peak_dbfs"],"baseline_true_peak_dbtp":m["true_peak_dbtp"],
        "all_crop_bound_dbtp":want_all,"ceiling_dbtp":CEILING,"gain_db":r["gain_db"],
        "delivered_true_peak_dbtp":r["measurements"]["true_peak_dbtp"],"ffmpeg_true_peak_dbtp":ff_peak,
        "ffmpeg_integrated_lufs":ff_lufs,"frames":SR,"pcm24_sha256":hashlib.sha256(pcm).hexdigest(),
        "float32_sha256":hashlib.sha256(f).hexdigest(),"exact_crop_and_reload":True,"six_channel_common_scalar":True,
        "refusals_preserved_old":True,"no_boost_on_quiet_source":True,"active_limiter_crop_exact":True,"over_96db_refused":True}))

if __name__=="__main__":
    exe=Path(os.environ.get("KIMO_BIN",ROOT/"target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-peak-safe-") as t,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(t))

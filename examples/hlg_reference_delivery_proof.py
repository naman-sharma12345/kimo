"""Native MCP BT.2100 reference-display HLG proof (no network, tiny fixture).
Usage: python examples/hlg_reference_delivery_proof.py /path/to/kimo-mcp NEW_OUT [--baseline /path/to/phase4-kimo-mcp]
Requires only Python stdlib, FFmpeg/ffprobe and existing mcp_client.py.
Tests numerical signal accuracy and tags; does not claim calibrated HDR playback.
"""
import argparse,json,math,struct,subprocess
from pathlib import Path
from mcp_client import Kimo,KimoError

W,H,FPS=64,48,24
WHITE=203.
PEAK=1000.
T=2/FPS
GAMMA=1.2+0.42*math.log10(PEAK/1000.)
A=.17883277;B=1-4*A;C=.5-A*math.log(4*A)
LUMA=(.2627,.6780,.0593)
SETTINGS=dict(enabled=True,working_gamut=1,input_gamut=1,input_transfer=0,
              output_gamut=1,output_transfer=7,reference_white=WHITE)
PATCHES=[(0.,0.,0.),(18.,18.,18.),(100.,100.,100.),(203.,203.,203.),
         (203.,101.5,50.75),(500.,250.,150.),(1000.,1000.,1000.),(50.,500.,100.)]

def f32(x):return struct.unpack("<f",struct.pack("<f",x))[0]
def hlg_oetf(x):return math.sqrt(3*x) if x<=1/12 else A*math.log(12*x-B)+C
def hlg_inv(x):return x*x/3 if x<=.5 else (math.exp((x-C)/A)+B)/12
def reference_nits(rgb):
    d=[v/PEAK for v in rgb]; y=sum(x*w for x,w in zip(d,LUMA))
    if y<=0:return (0.,0.,0.)
    scene=[x*y**((1-GAMMA)/GAMMA) for x in d]
    return tuple(hlg_oetf(min(1.,v)) for v in scene)
def display_nits(code):
    scene=[hlg_inv(x) for x in code];y=sum(x*w for x,w in zip(scene,LUMA))
    return tuple(PEAK*y**(GAMMA-1)*v if y else 0. for v in scene)
def pq_code(nits):
    p=(nits/10000)**(2610/16384)
    return ((3424/4096+2413/128*p)/(1+2392/128*p))**(2523/32)
def pq_nits(code):
    p=code**(32/2523)
    return 10000*(max(p-3424/4096,0)/(2413/128-2392/128*p))**(16384/2610)

def float_tiff(path,patches):
    # Minimal independently authored RGB uncompressed IEEE float TIFF.
    pixels=[tuple(f32(v/WHITE) for v in patches[x//8]) for y in range(H) for x in range(W)]
    count=10;off=8+2+count*12+4;bits=off;sample=bits+6;start=sample+6
    fields=[(256,4,1,W),(257,4,1,H),(258,3,3,bits),(259,3,1,1),
            (262,3,1,2),(273,4,1,start),(277,3,1,3),(278,4,1,H),
            (279,4,1,W*H*12),(339,3,3,sample)]
    header=b"II"+struct.pack("<HI",42,8)+struct.pack("<H",count)
    header+=b"".join(struct.pack("<HHII",*v) for v in fields)
    header+=struct.pack("<IHHHHHH",0,32,32,32,3,3,3)
    path.write_bytes(header+b"".join(struct.pack("<fff",*v) for v in pixels))
    return pixels

def raw(path,pix="rgba64le",limit=None):
    cmd=["ffmpeg","-v","error","-i",str(path),"-map","0:v:0"]
    if limit is not None:cmd+=["-frames:v",str(limit)]
    return subprocess.check_output(cmd+["-f","rawvideo","-pix_fmt",pix,"-"])

def tiff_payload(path):
    # Native TIFF interchange writes uncompressed strips; labels may differ
    # between scene-linear and explicitly declared display-linear masters.
    b=path.read_bytes()
    endian="<" if b[:2]==b"II" else ">"
    assert struct.unpack_from(endian+"H",b,2)[0]==42
    off=struct.unpack_from(endian+"I",b,4)[0]
    n=struct.unpack_from(endian+"H",b,off)[0]
    values={}
    for i in range(n):
        tag,kind,count,loc=struct.unpack_from(endian+"HHII",b,off+2+i*12)
        if tag not in (259,273,279):continue
        typ,size={3:("H",2),4:("I",4)}[kind]
        data=b[off+2+i*12+8:off+2+i*12+12] if count*size<=4 else b[loc:loc+count*size]
        values[tag]=struct.unpack_from(endian+typ*count,data)
    assert values[259]==(1,)
    assert len(values[273])==len(values[279])
    return b"".join(b[i:i+n] for i,n in zip(values[273],values[279]))

def reject(k,tool,**args):
    try:k.call(tool,**args)
    except KimoError as e:return str(e)
    raise AssertionError(f"{tool} accepted invalid request")
def stream(path):
    return json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0",
           "-count_frames","-show_entries","stream=width,height,pix_fmt,color_primaries,color_space,color_transfer,color_range,nb_read_frames",
           "-of","json",str(path)]))["streams"][0]
def still_error(path,expected):
    b=raw(path,limit=1);assert len(b)==W*H*8
    codes=list(struct.iter_unpack("<HHHH",b));max_error=0.;max_nits=0.
    for i,p in enumerate(codes):
        target=reference_nits(expected[i])
        max_error=max(max_error,max(abs(p[j]-target[j]*65535) for j in range(3)))
        reconstructed=display_nits([p[j]/65535 for j in range(3)])
        max_nits=max(max_nits,max(abs(reconstructed[j]-expected[i][j]) for j in range(3)))
        assert p[3]==65535
    assert max_error<=2.0,max_error
    return b,max_error,max_nits

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("output",type=Path);p.add_argument("--baseline",type=Path);a=p.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False);source=o/"source-float.tiff"
    pixels=float_tiff(source,PATCHES);display=[tuple(v*WHITE for v in px) for px in pixels]
    q=dict(SETTINGS,hlg_reference_peak_nits=PEAK);res={}
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS)
        asset=k.call("import_media",path=str(source))["asset_id"]
        track=k.call("add_track")["track_id"]
        clip=k.call("add_clip",track_id=track,source_type="media",asset_id=asset,start=0,duration=T)["clip_id"]
        k.call("set_color_pipeline",settings=SETTINGS)
        k.call("render_high_bit_still",time=0,path=str(o/"scene-hlg.png"))
        k.call("render_float_tiff",time=0,path=str(o/"working-before.tiff"))
        k.call("save_project",path=str(o/"legacy.kimo"))
        assert "hlg_reference_peak_nits" not in json.loads((o/"legacy.kimo").read_text())["color_pipeline"]
        k.call("set_color_pipeline",settings=q)
        k.call("inspect_color_pipeline")
        k.call("render_high_bit_still",time=0,path=str(o/"reference-hlg.png"))
        k.call("render_float_tiff",time=0,path=str(o/"working-after.tiff"))
        assert tiff_payload(o/"working-before.tiff")==tiff_payload(o/"working-after.tiff")
        assert b"declared display-linear working master" in (o/"working-after.tiff").read_bytes()
        still,err,nits_err=still_error(o/"reference-hlg.png",display)
        res.update(independent_max_16bit_code_error=err,reference_display_max_nits_error=nits_err,
                   working_float_bytes_identical=True,white203_signal=struct.unpack_from("<H",still,8*(3*8+4))[0]/65535.)
        assert abs(res["white203_signal"]-0.7498773646321735)<2/65535
        assert raw(o/"scene-hlg.png")!=still
        for tool,args in [("render_frame",dict(time=0,path=str(o/"unsupported.png"))),
                          ("export",dict(path=str(o/"unsupported.mp4"),audio=False)),
                          ("set_clip_input_color",dict(clip_id=clip,gamut=1,transfer=7))]:
            reject(k,tool,**args)
        assert not (o/"unsupported.png").exists() and not (o/"unsupported.mp4").exists()
        # No bypass may repurpose the high-bit HLG display transform as
        # arbitrary legacy RGBA8/SDR output, or overwrite unrelated masters.
        prior=o/"prior-custom.mp4";prior.write_bytes(b"prior master")
        for tool,args in [
            ("export_format",dict(path=str(prior),format="hevc_10bit",overwrite=True)),
            ("export_job_start",dict(path=str(o/"unsupported-job.mp4"),dir=str(o/"restricted-job"))),
            ("preview_stream",dict(op="start",dir=str(o/"restricted-preview"),time=0)),
            ("join_export",dict(parts=[str(prior)],path=str(o/"unsupported-join.mp4"),start=0)),
            ("export_aces2_reference_video",dict(path=str(o/"unsupported-aces.mp4")))]:
            error=reject(k,tool,**args);assert "HLG reference display delivery" in error,error
        assert prior.read_bytes()==b"prior master"
        assert all(not (o/name).exists() for name in ["unsupported-job.mp4","restricted-job","restricted-preview","unsupported-join.mp4","unsupported-aces.mp4"])
        res["unsupported_routes_rejected_and_prior_bytes_kept"]=True
        for bad in [dict(q,output_transfer=6),dict(q,tone_map=True),dict(q,gamut_compress=True),dict(q,reference_white=1100),dict(q,hlg_reference_peak_nits=399),dict(q,input_transfer=4)]:
            reject(k,"set_color_pipeline",settings=bad)
        k.call("save_project",path=str(o/"reference.kimo"))
        assert json.loads((o/"reference.kimo").read_text())["color_pipeline"]["hlg_reference_peak_nits"]==PEAK
        for fmt,name,matrix,ran,pix in [("ffv1_16","reference.mkv","gbr","pc","gbrp16le"),("hevc10","reference.mp4","bt2020nc","tv","yuv420p10le")]:
            path=o/name;k.call("export_high_bit",path=str(path),format=fmt,crf=0)
            s=stream(path)
            assert (s["color_primaries"],s["color_transfer"],s["color_space"],s["color_range"],s["pix_fmt"],s["nb_read_frames"])==("bt2020","arib-std-b67",matrix,ran,pix,"2"),s
            res[fmt+"_stream"]=s
        b=raw(o/"reference.mkv")
        assert b==still*2
        res["ffv1_exact_still_and_two_frame_parity"]=True
        yuv=raw(o/"reference.mp4","yuv420p10le",1)
        y=struct.unpack_from("<H",yuv,2*(W*24+28))[0]
        expected_y=64+876*reference_nits((203,203,203))[0]
        assert abs(y-expected_y)<=5,(y,expected_y)
        res["HEVC10_neutral_limited_code_error"]=abs(y-expected_y)
        # Independently construct 16-bit PQ input, then use the native integer
        # input decoding path. Expected display nits come from quantized source.
        pq=o/"pq-source.png";words=[];pq_display=[]
        for rgb in PATCHES:
            rgb=tuple(min(v,900.) for v in rgb)
            code=[round(pq_code(v)*65535) for v in rgb]
            for _ in range(8):words.append(struct.pack("<HHHH",*code,65535));pq_display.append(tuple(pq_nits(v/65535) for v in code))
        subprocess.run(["ffmpeg","-v","error","-y","-f","rawvideo","-pix_fmt","rgba64le","-s",f"{W}x{H}","-i","-","-frames:v","1",str(pq)],input=b"".join(words)*H,check=True)
        aid=k.call("import_media",path=str(pq))["asset_id"]
        k.call("replace_clip_media",clip_id=clip,asset_id=aid,in_point=0)
        k.call("set_clip_input_color",clip_id=clip,gamut=1,transfer=6)
        k.call("render_high_bit_still",time=0,path=str(o/"pq-to-hlg.png"))
        # PQ test peak deliberately 900 nits, below the strict 1000-nit limit.
        _,pqerr,_=still_error(o/"pq-to-hlg.png",pq_display*H)
        res["PQ_to_HLG_16bit_input_max_code_error"]=pqerr
        # Restore first good clip and append a late invalid display pixel.
        k.call("load_project",path=str(o/"reference.kimo"))
        bad=o/"bad.tiff";float_tiff(bad,[(1100.,1100.,1100.)]*8)
        aid=k.call("import_media",path=str(bad))["asset_id"]
        k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=T,duration=1/FPS)
        old=o/"old.mkv";old.write_bytes(b"previous master")
        reject(k,"export_high_bit",path=str(old),format="ffv1_16")
        assert old.read_bytes()==b"previous master"
        fresh=o/"fresh.mkv";reject(k,"export_high_bit",path=str(fresh),format="ffv1_16")
        assert not fresh.exists() and not list(o.glob(".kimo-render-*"))
        res["late_invalid_preserves_prior_master_and_no_partial_output"]=True
    if a.baseline:
        with Kimo(str(a.baseline.resolve())) as k:
            k.call("load_project",path=str(o/"legacy.kimo"))
            k.call("render_high_bit_still",time=0,path=str(o/"baseline-scene-hlg.png"))
        assert raw(o/"baseline-scene-hlg.png")==raw(o/"scene-hlg.png")
        res["legacy_scene_hlg_baseline_pixel_exact"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

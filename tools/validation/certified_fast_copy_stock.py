"""Actual background export default safe stream-copy qualification on CC0 stock.

A deliberately retimestamped VFR stock derivative has *exactly* 25fps
average but nonuniform 20/40/60ms presentation intervals. The ordinary
canonical output is independently checked against explicit render-only;
the exact whole native B-picture CFR positive is genuinely stream-copied.
No music/audio, no parity or universal performance claim.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
from PIL import Image, ImageDraw
from certified_original_seek_stock import environment
from verified_vfr_stock import Kimo, file_sha

W,H,FPS,N=192,108,25,100


def ff(args):
    return subprocess.check_output(["ffmpeg","-v","error","-nostdin","-threads","1"]+list(args))


def author(stock,dest,b=2,sar="1",tag="bt709"):
    ff(["-stream_loop","10","-i",str(stock),"-an","-vf",f"fps=25,scale={W}:{H}:in_range=tv:out_range=tv:in_color_matrix=bt709:out_color_matrix=bt709,setsar={sar}","-t","4","-filter_threads","1",
        "-c:v","libx264","-preset","veryfast","-crf","17","-g","50","-bf",str(b),"-sc_threshold","0","-threads:v","1","-pix_fmt","yuv420p",
        "-x264-params",f"colorprim={tag}:transfer={tag}:colormatrix={tag}:open-gop=0:repeat-headers=1","-color_range","tv","-colorspace",tag,"-color_primaries",tag,"-color_trc",tag,"-chroma_sample_location","left","-video_track_timescale","1000","-n",str(dest)])


def info(p):
    return json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_streams","-show_packets","-show_data_hash","sha256","-show_entries","stream=codec_name,codec_tag_string,profile,level,pix_fmt,width,height,field_order,sample_aspect_ratio,color_range,color_space,color_transfer,color_primaries,chroma_location,time_base,r_frame_rate,avg_frame_rate,nb_frames,has_b_frames,extradata_hash,duration_ts:packet=pts,dts,duration,size,data_hash,flags","-of","json",str(p)]))


def native_raw(p):
    return ff(["-xerror","-err_detect","explode","-i",str(p),"-map","0:v:0","-an","-sn","-dn","-pix_fmt","yuv420p","-threads:v","1","-fps_mode","passthrough","-f","rawvideo","-"])


def set_project(k,src,dur):
    k.call("new_project",width=W,height=H,fps=FPS,render_quality="legacy")
    aid=k.call("import_media",path=str(src))["asset_id"];track=k.call("add_track")["track_id"]
    k.call("add_clip",track_id=track,source_type="media",asset_id=aid,start=0,duration=dur)


def actual_job(k,out,extra=None):
    start=time.perf_counter();res=k.call("export_job_start",path=str(out),chunk_s=2,crf=16,wait=True,**(extra or {}))
    status=res["status"];assert k.call("job_status",job_id=res["job_id"])["state"]==status["state"]
    return res,time.perf_counter()-start


def assert_rendered(res):
    assert res["path_used"]["mode"]=="render",res
    status=res["status"];assert status["state"]=="done",status
    assert status["result"]["verified"] and status["result"]["rendered"],status
    assert all(r["via"]=="render" for r in status["result"]["rendered"]),status


def mutate_wrapper(folder):
    folder.mkdir();exe=shutil.which("ffmpeg");assert exe
    f=folder/"ffmpeg"
    f.write_text(f'''#!{sys.executable}\nimport os,sys,pathlib,json,subprocess,hashlib\na=sys.argv[1:];rc=subprocess.call([{exe!r}]+a)\nif rc==0 and "-c:v" in a and a[a.index("-c:v")+1]=="copy":\n    q=pathlib.Path(os.environ["KIMO_COPY_MUTATE_SOURCE"]);st=q.stat();before=hashlib.sha256(q.read_bytes()).hexdigest()\n    with q.open("r+b") as z:z.seek(-1,2);assert z.read(1)==b"4";z.seek(-1,2);z.write(b"5")\n    os.utime(q,ns=(st.st_atime_ns,st.st_mtime_ns));assert q.stat().st_size==st.st_size and q.stat().st_mtime_ns==st.st_mtime_ns\n    snap=pathlib.Path(a[a.index("-i")+1]);assert snap.name=="source.mp4" and snap.parent.name.startswith("kimo-private-original-seek-")\n    pathlib.Path(os.environ["KIMO_COPY_MUTATION_TRACE"]).write_text(json.dumps({{"same_stat":True,"input_snapshot":str(snap),"before":before,"snapshot_sha256":hashlib.sha256(snap.read_bytes()).hexdigest(),"after":hashlib.sha256(q.read_bytes()).hexdigest()}}))\nsys.exit(rc)\n''')
    f.chmod(0o755)


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);stock=a.stock.resolve();engine=str(a.engine.resolve())
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="3835d09b8ed499b1f808c39789da5be9c7990381";stock_sha=file_sha(stock)
    cfr=out/"stock-cfr-bframes.mp4";author(stock,cfr)
    with cfr.open("ab") as f:f.write(b"\0\0\0\x0cfree1234")
    no_b=out/"stock-cfr-no-bframes.mp4";author(stock,no_b,b=0)
    vfr=out/"stock-same-average-vfr.mp4"
    ff(["-copyts","-i",str(no_b),"-an","-c:v","copy","-bsf:v","setts=pts=PTS-20*eq(mod(N\\,2)\\,1)*lt(N\\,99):dts=DTS-20*eq(mod(N\\,2)\\,1)*lt(N\\,99):duration=DURATION","-video_track_timescale","1000","-n",str(vfr)])
    sar=out/"stock-nonsquare.mp4";author(stock,sar,sar="4/3")
    sd=out/"stock-non709.mp4";author(stock,sd,tag="smpte170m")
    sd_no_b=out/"stock-non709-no-bframes.mp4";author(stock,sd_no_b,b=0,tag="smpte170m")
    concat=out/"mixed_sps_list.txt";concat.write_text("file 'stock-cfr-no-bframes.mp4'\nfile 'stock-non709-no-bframes.mp4'\n")
    mid_sps=out/"stock-midstream-sps-change.mp4"
    ff(["-f","concat","-safe","0","-i",str(concat),"-an","-c:v","copy","-video_track_timescale","1000","-n",str(mid_sps)])
    # The container header still advertises BT.709 with exact native CFR,
    # while actual decoded SPS interpretation changes halfway through.
    h=info(mid_sps)["streams"][0];assert h["color_space"]=="bt709" and h["avg_frame_rate"]=="25/1" and h["nb_frames"]==str(N*2)
    changes=json.loads(subprocess.check_output(["ffprobe","-v","error","-select_streams","v:0","-show_frames","-show_entries","frame=best_effort_timestamp,color_space,color_primaries,color_transfer","-of","json",str(mid_sps)]))["frames"]
    assert len(changes)==N*2 and changes[N-1]["color_space"]=="bt709" and changes[N]["color_space"]=="smpte170m"
    srcs=[cfr,no_b,vfr,sar,sd,sd_no_b,mid_sps];sha={str(p):file_sha(p) for p in srcs};native=info(cfr);vfr_info=info(vfr)
    assert native["streams"][0]["nb_frames"]==str(N) and native["streams"][0]["has_b_frames"]>0
    ticks=sorted(p["pts"] for p in vfr_info["packets"]);gaps=sorted(set(y-x for x,y in zip(ticks,ticks[1:])))
    assert gaps==[20,40,60] and vfr_info["streams"][0]["avg_frame_rate"]=="25/1" and vfr_info["streams"][0]["duration_ts"]==4000
    reports={}; masters=[];env={"KIMO_HWACCEL":"off","KIMO_ORIGINAL_CONTINUATION":None,"KIMO_DECODE_SEEK":"off","KIMO_FAST_COMPOSE":"off"}
    with environment(env), Kimo(engine) as k:
        set_project(k,cfr,4);master=out/"native-lossless-master.mp4";master.write_bytes(b"prior master");res, seconds=actual_job(k,master)
        assert res["path_used"]["mode"]=="stream_copy",res
        status=res["status"];assert status["state"]=="done",status;vr=status["result"]["verify"];assert vr["all_packet_payload_sha256_equal"] and vr["complete_native_yuv420p_frame_sha256_equal"] and vr["decoded_frames"]==N and vr["decoder_interpretation_equal"]
        copied=info(master);assert copied==native,"independent stream metadata/payload/clock mismatch"
        p,q=native_raw(cfr),native_raw(master);assert p==q and len(p)==N*W*H*3//2
        reports["whole_B_CFR"]={"native_frames":N,"native_yuv420p_bytes":len(p),"native_decoded_sha256":hashlib.sha256(p).hexdigest(),"entire_packet_payload_and_clock_and_interpretation_equal":True,"seconds":seconds,"mode":res["path_used"]["mode"]}
        masters.append(("Native whole CFR lossless",master))
        for name,source,dur,frames in [("same_average_VFR",vfr,4,N),("trimmed_B_tail",cfr,99/FPS,99),("non_square_pixel",sar,4,N),("non_BT709",sd,4,N),("midstream_SPS_change",mid_sps,8,N*2)]:
            set_project(k,source,dur);default=out/f"{name}-default.mp4";ordinary=out/f"{name}-canonical.mp4"
            d,td=actual_job(k,default);assert_rendered(d);c,tc=actual_job(k,ordinary,{"fast":False,"hybrid":False});assert_rendered(c)
            x,y=native_raw(default),native_raw(ordinary);assert x==y and len(x)==frames*W*H*3//2,(name,len(x),len(y))
            vi=info(default);step=int(vi["streams"][0]["duration_ts"])//frames;assert sorted(p["pts"]for p in vi["packets"])==[i*step for i in range(frames)]
            if name=="midstream_SPS_change":assert "decoded source frame interpretation" in d["path_used"]["why_not_fast"],d
            reports[name]={"mode":d["path_used"]["mode"],"why_not_fast":d["path_used"]["why_not_fast"],"canonical_native_yuv420p_bytes":len(x),"equal_raw_sha256":hashlib.sha256(x).hexdigest(),"record_frames":frames,"seconds_default":td,"seconds_explicit_canonical":tc}
            masters.append((name.replace("_"," ")+" canonical",default))
            if name=="same_average_VFR":
                ip=Path(str(default)+".chunks")/"index.json";index=json.loads(ip.read_text());entries=list(index["chunks"].values());assert len(entries)==2 and all(e["producer"]=="canonical_v1" for e in entries)
                # Identical previously indexed media bytes/dependency hashes,
                # but absent/legacy producer proof: default fallback must
                # re-render, never bless the old cache as canonical.
                entries[0].pop("producer");entries[1]["producer"]="legacy_hybrid";ip.write_text(json.dumps(index))
                mr,_=actual_job(k,default);assert_rendered(mr);result=mr["status"]["result"]
                assert not result["reused"] and all(r["reason"]=="unverified_prior_route" for r in result["rendered"]),result
                assert native_raw(default)==x
                rr,_=actual_job(k,default);r=rr["status"]["result"];assert rr["status"]["state"]=="done" and sorted(r["reused"])==[0,1] and not r["rendered"],rr
                assert native_raw(default)==x and all(e["producer"]=="canonical_v1" for e in json.loads(ip.read_text())["chunks"].values())
                reports[name]["prior_unknown_and_hybrid_re_rendered_then_canonical_reused"]=True
    # Real copy subprocess completes against immutable original A, then the
    # authored original name changes to same-size/mtime B before final proof.
    if os.name=="posix":
        wrapper=out/"fault-wrapper";mutate_wrapper(wrapper)
        log=out/"actual-copy-mutation.json";old=out/"preserve-prior-movie.mp4";old.write_bytes(master.read_bytes());prior_sha=file_sha(old)
        mt=cfr.stat().st_mtime_ns
        fault={**env,"PATH":str(wrapper)+os.pathsep+os.environ["PATH"],"KIMO_COPY_MUTATE_SOURCE":str(cfr),"KIMO_COPY_MUTATION_TRACE":str(log)}
        try:
            with environment(fault),Kimo(engine) as k:
                set_project(k,cfr,4);res,_=actual_job(k,old)
                assert res["path_used"]["mode"]=="stream_copy" and res["status"]["state"]=="failed",res
                assert "export_unverified" in res["status"]["error"],res
            mutation=json.loads(log.read_text());assert mutation["before"]==mutation["snapshot_sha256"]==sha[str(cfr)] and mutation["after"]!=mutation["before"] and mutation["same_stat"]
            assert file_sha(old)==prior_sha and not list(out.glob(".kimo-render-*")) and not Path(mutation["input_snapshot"]).parent.exists()
            reports["stale_source_after_actual_remux"]={"typed_error":res["status"]["error"],"native_snapshot_hash_equal":True,"prior_master_unchanged":True,"same_size_mtime":True}
        finally:
            if file_sha(cfr)!=sha[str(cfr)]:
                with cfr.open("r+b") as f:f.seek(-1,2);f.write(b"4")
                os.utime(cfr,ns=(cfr.stat().st_atime_ns,mt))
    assert file_sha(stock)==stock_sha and all(file_sha(Path(p))==digest for p,digest in sha.items())
    canvas=Image.new("RGB",(W*3,(H+24)*len(masters)),(18,24,32));draw=ImageDraw.Draw(canvas)
    for y,(name,master) in enumerate(masters):
        count=len(info(master)["packets"])
        for x,i in enumerate((0,count//2,count-1)):
            raw=ff(["-i",str(master),"-vf",f"select=eq(n\\,{i})","-frames:v","1","-filter_threads","1","-pix_fmt","rgb24","-f","rawvideo","-"])
            canvas.paste(Image.frombytes("RGB",(W,H),raw),(x*W,y*(H+24)));draw.text((x*W+3,y*(H+24)+H+2),f"{name[:25]} | {i}",fill="white")
    canvas.save(out/"certified-fast-copy-stock-panel.png")
    report={"engine_sha256":file_sha(Path(engine)),"real_stock_sha256":stock_sha,"source_hashes":sha,"average_vfr_rate":"25/1","source_VFR_pts_intervals_ms":gaps,"cases":reports,"scope":"Native actual CPU stock stream copy and canonical fallback. No universal speed claim."}
    (out/"proof.json").write_text(json.dumps(report,indent=2));print(json.dumps(report,indent=2))


if __name__=="__main__":main()

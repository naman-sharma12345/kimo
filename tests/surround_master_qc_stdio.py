"""Actual standalone finished-master QC with independent PCM/BWF and FFmpeg oracles."""
import hashlib
import json
import math
import os
import struct
import tempfile
from pathlib import Path

from surround_master_stdio import Kimo, ROOT, NAMES, refused
from surround_delivery_stdio import ffmpeg_meter, decode

SR=48000
N=48000
REF=2250000017
BASE=1<<23
MASK=0x60f
U32=lambda v:struct.pack("<I",v)
GUID=bytes.fromhex("0100000000001000800000aa00389b71")
FGUID=bytes.fromhex("0300000000001000800000aa00389b71")
sha=lambda b:hashlib.sha256(b).hexdigest()


def chunk(tag,b,override=None):
    return tag+U32(len(b) if override is None else override)+b+bytes(len(b)%2)


def fixture(raw, *, floating=False, rf64=False, mask=MASK, reference=REF,
            duplicate_bext=False, count_delta=0, fact_delta=0, playlist=False):
    align=24 if floating else 18
    frames=len(raw)//align
    bits=32 if floating else 24
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,6,SR,SR*align,align,bits,22,bits,mask,FGUID if floating else GUID)
    pre=chunk(b"fmt ",fmt)+chunk(b"JUNK",b"abc")
    if reference is not None:
        b=bytearray(602)
        struct.pack_into("<QH",b,338,reference,2)
        t=chunk(b"bext",b)
        pre+=t+(t if duplicate_bext else b"")
    if floating:
        pre+=chunk(b"fact",U32(frames+fact_delta))
    if playlist:pre+=chunk(b"plst",U32(0))
    # Legitimate external ancillary metadata can follow data; all must be
    # included in the identity digest independently of the PCM payload.
    post=chunk(b"LIST",b"INFO"+chunk(b"INAM",b"QC fixture\0"))
    parts=pre+chunk(b"data",raw,0xffffffff if rf64 else None)+post
    if rf64:
        ds=struct.pack("<QQQI",4+36+len(parts),len(raw),frames+count_delta,0)
        return b"RF64"+U32(0xffffffff)+b"WAVE"+chunk(b"ds64",ds)+parts
    return b"RIFF"+U32(4+len(parts))+b"WAVE"+parts


def pcm_fixture():
    arr=[]
    for i in range(N):
        a=4*round(.25*math.sin(math.tau*200*i/SR)*BASE/4)
        b=4*round(.125*math.cos(math.tau*300*i/SR)*BASE/4)
        arr.append([a,-a,BASE//80,0,b,a//2])
    raw=b"".join(v.to_bytes(3,"little",signed=True) for row in arr for v in row)
    return raw, [[v/BASE for v in row] for row in arr]


def float_fixture():
    raw=b"".join(struct.pack("<6f",1.5 if i%4<2 else -1.5,
                           -1.5 if i%4<2 else 1.5,0.,.5,0.,.125) for i in range(N))
    return raw,list(struct.iter_unpack("<6f",raw))


def check_stats(result,rows,floating=False):
    means=[]
    columns=list(zip(*rows))
    for j,(name,col,q) in enumerate(zip(NAMES,columns,result["speakers"])):
        assert q["speaker"]==name
        mean=math.fsum(col)/len(col);means.append(mean)
        rms=math.sqrt(math.fsum(v*v for v in col)/len(col))
        assert abs(q["mean_dc_linear"]-mean)<1e-10
        assert abs(q["rms_linear"]-rms)<1e-10
        assert q["sample_peak_linear"]==max(map(abs,col))
        assert q["digital_zero_samples"]==sum(v==0. for v in col)
        assert q["digital_silence"]==all(v==0. for v in col)
        assert q["over_unity_samples"]==sum(abs(v)>1 for v in col)
        assert q["pcm24_rail_samples"]==(None if floating else sum(v in (-1.,(BASE-1)/BASE) for v in col))
    assert len(result["centered_correlations"])==15
    for r in result["centered_correlations"]:
        a=NAMES.index(r["first"]);b=NAMES.index(r["second"])
        aa=[v-means[a] for v in columns[a]];bb=[v-means[b] for v in columns[b]]
        norm=math.sqrt(math.fsum(v*v for v in aa)*math.fsum(v*v for v in bb))
        wanted=math.fsum(x*y for x,y in zip(aa,bb))/norm if norm>0 else None
        found=r["centered_correlation"]
        assert (found is None) if wanted is None else abs(found-wanted)<1e-9,(r,wanted)


def proof(k,d,native_roundtrip=True):
    c=k.call
    c("new_project",width=64,height=64,fps=25)
    state=c("get_project")
    raw,rows=pcm_fixture()
    src=d/"verified broadcast.wav"
    original=fixture(raw)
    src.write_bytes(original)
    def qc(file,**opts):
        return c("inspect_surround_master_qc",path=str(file),**opts)
    measured=qc(src)
    assert measured["qc_status"]=="measured" and not measured["checks"] and measured["source_checked_twice"]
    assert measured["file_sha256"]==sha(original) and measured["pcm_sha256"]==sha(raw)
    assert measured["encoding"]=="pcm24" and measured["container"]=="WAVE"
    assert measured["file_bytes"]==len(original) and measured["sample_frames"]==N
    assert measured["bwf"]=={"version":2,"time_reference_samples":REF}
    assert measured["channel_order"]==NAMES and measured["layout"]=="5.1(side)"
    assert decode(src)==raw
    check_stats(measured,rows)
    li,tp=ffmpeg_meter(src);m=measured["delivery"]["measurements"]
    assert abs(m["integrated_lufs"]-li)<0.11 and abs(m["true_peak_dbtp"]-tp)<0.20
    verified=qc(src,expected_sha256=sha(original),expected_sample_frames=str(N),
                expected_time_reference_samples=str(REF),require_bwf=True,
                required_signal_channels=["FL","FR","FC","SL","SR"],max_abs_dc=.02,no_over_unity=True,
                pair_checks=[{"first":"FL","second":"FR","max":-.99999},
                             {"first":"FL","second":"SL","min":-.001,"max":.001},
                             {"first":"FL","second":"SR","min":.99999}],
                delivery={"mode":"verify","target_lufs":li,"tolerance_lu":.2,"max_true_peak_dbtp":-2})
    assert verified["qc_status"]=="verified_requested_checks" and len(verified["checks"])==25
    assert all(x["passed"] for x in verified["checks"]) and verified["delivery"]["target_met"]
    assert measured["speakers"]==verified["speakers"] and measured["delivery"]["measurements"]==verified["delivery"]["measurements"]

    fraw,frows=float_fixture()
    flot=d/"float rf64 master.wav";fwhole=fixture(fraw,floating=True,rf64=True)
    flot.write_bytes(fwhole)
    f=qc(flot,expected_sha256=sha(fwhole),expected_sample_frames=N,expected_time_reference_samples=str(REF))
    assert f["container"]=="RF64" and f["encoding"]=="float32" and f["pcm_sha256"]==sha(fraw)
    assert f["speakers"][0]["over_unity_samples"]==N and f["speakers"][1]["over_unity_samples"]==N
    check_stats(f,frows,floating=True)
    import subprocess
    decoded=subprocess.check_output(["ffmpeg","-v","error","-i",str(flot),"-map","0:a:0","-c:a","pcm_f32le","-f","f32le","-"])
    assert decoded==fraw
    # Rail hits are merely exact integer codes, not proof of clipping.
    rails=d/"rail checks.wav"
    q=[-BASE,BASE-1,0,0,0,0]
    railraw=b"".join(v.to_bytes(3,"little",signed=True) for v in q)+raw[18:]
    rails.write_bytes(fixture(railraw,reference=None))
    rq=qc(rails)
    assert rq["speakers"][0]["pcm24_rail_samples"]==1 and rq["speakers"][1]["pcm24_rail_samples"]==1 and rq["bwf"] is None
    refused(lambda:qc(rails,require_bwf=True),"require_bwf")
    refused(lambda:qc(flot,no_over_unity=True),"no_over_unity")
    refused(lambda:qc(src,required_signal_channels=["LFE"]),"LFE required signal")
    refused(lambda:qc(src,max_abs_dc=.001),"FC max_abs_dc")
    refused(lambda:qc(src,pair_checks=[{"first":"FR","second":"FL","min":0}]),"centered correlation")
    refused(lambda:qc(src,pair_checks=[{"first":"LFE","second":"FL","min":-1}]),"null")
    refused(lambda:qc(src,expected_sample_frames=N+1),"sample_frames")
    refused(lambda:qc(src,expected_time_reference_samples=str(REF+1)),"bwf_time_reference_samples")
    refused(lambda:qc(src,delivery={"mode":"verify","max_true_peak_dbtp":-24}),"delivery loudness/true peak")
    refused(lambda:qc(src,delivery={"mode":"peak_safe","max_true_peak_dbtp":-3}),"read-only")
    refused(lambda:qc(src,pair_checks=[{"first":"FL","second":"FR","min":-1},{"first":"FR","second":"FL","max":1}]),"nonduplicate")
    bad=d/"bad.wav"
    for content,phrase in [
        (fixture(raw,mask=0x3f),"declared speaker mask"),
        (fixture(raw,rf64=True,count_delta=1),"actual data extent"),
        (fixture(raw,duplicate_bext=True),"duplicate"),
        (fixture(fraw,floating=True,fact_delta=1),"fact"),
        (fixture(raw,playlist=True),"unsupported"),
        (original[:-1],"size-consistent"),
        (fixture(struct.pack("<f",float("nan"))+fraw[4:],floating=True),"nonfinite"),
    ]:
        bad.write_bytes(content)
        refused(lambda:qc(bad),phrase)
    st=src.stat();decoy=bytearray(original)
    decoy[decoy.index(b"data")+8]^=1
    src.write_bytes(decoy);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    refused(lambda:qc(src,expected_sha256=sha(original)),"full_file_sha256")
    src.write_bytes(original)
    assert src.read_bytes()==original and flot.read_bytes()==fwhole
    assert c("get_project")==state
    native_packages=None
    if native_roundtrip:
        # Real authored Kimo masters/stem package, not only independently
        # written inputs: the standalone direct QC must verify the outputs
        # of different native delivery tools at the same BWF sample clock.
        import tarfile
        asset=c("import_media",path=str(src))["asset_id"]
        c("pin_original_media",asset_ids=[asset])
        tid=c("add_audio_clip",asset_id=asset,start=0,duration=1.)["track_id"]
        c("set_surround_mix",graph={"routes":[{"track_id":tid,"source":"native_5_1"}]})
        before=c("get_project")
        direct=d/"native-master.wav";flo=d/"native-float.wav"
        c("export_surround_master",path=str(direct))
        fr=c("export_surround_float_master",path=str(flo),timeline_origin_samples=str(REF))
        expected_flo=b"".join(struct.pack("<6f",*row) for row in rows)
        direct_q=qc(direct,expected_sha256=sha(direct.read_bytes()),expected_sample_frames=N)
        float_q=qc(flo,expected_sha256=sha(flo.read_bytes()),expected_sample_frames=N,expected_time_reference_samples=str(REF))
        assert direct_q["pcm_sha256"]==sha(raw) and direct_q["bwf"] is None
        assert float_q["pcm_sha256"]==fr["pcm_f32le_sha256"]==sha(expected_flo)
        package=d/"native-surround-package.tar"
        c("export_surround_stems",path=str(package),master_input=True,timeline_origin_samples=str(REF))
        inspected=c("inspect_surround_stems",path=str(package))
        # Fixed engine-controlled member names only; no general TAR extraction.
        native_packages={}
        with tarfile.open(package,"r:") as t:
            for name,payload in [("master.wav",raw),("master-input.wav",expected_flo)]:
                b=t.extractfile(name).read()
                file=d/("verified-"+name);file.write_bytes(b)
                q=qc(file,expected_sha256=sha(b),expected_sample_frames=N,
                     expected_time_reference_samples=str(REF),require_bwf=True)
                assert q["bwf"]["time_reference_samples"]==REF and q["pcm_sha256"]==sha(payload)
                native_packages[name]={"frames":N,"reference":REF,"pcm_sha256":q["pcm_sha256"],
                                       "file_sha256":q["file_sha256"]}
        assert inspected and c("get_project")==before
    print(json.dumps({"pcm24_frames":N,"float32_frames":N,"pcm24_file_sha256":sha(original),
                      "float32_file_sha256":sha(fwhole),"verified_checks":len(verified["checks"]),
                      "pcm24_bwf_reference":REF,"float32_bwf_reference":REF,"all_15_correlations_exact":True,
                      "pcm24_integrated_lufs":m["integrated_lufs"],"pcm24_true_peak_dbtp":m["true_peak_dbtp"],
                      "independent_ffmpeg_lufs":li,"independent_ffmpeg_dbtp":tp,
                      "float_over_unity_words":2*N,"refusals_preserved_originals":True,"actual_native_synchronized_package":native_packages}))

if __name__=="__main__":
    exe=Path(os.environ.get("KIMO_BIN",ROOT/"target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-master-qc-") as t,Kimo(str(exe),timeout=180) as k:
        proof(k,Path(t))

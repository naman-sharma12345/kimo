"""Actual native shared 5.1 film-pitch conform; original nonmusical test tones."""
import cmath
import copy
import hashlib
import json
import math
import os
import struct
import tempfile
from pathlib import Path

from surround_master_stdio import Kimo, ROOT, refused
from surround_native_src_stdio import wave
from surround_float_master_stdio import read
from surround_schema_stdio import strict_valid, tools_schema

SR = 48000
BASE = 1 << 23


def fixture(path, rate, impulse=False):
    w = bytearray()
    for i in range(rate * 2):
        q = round(.25 * math.sin(math.tau*200*i/rate) * BASE)
        half, fourth = round(q/2), round(q/4)
        x = [q, -q, half, -half, fourth, -fourth]
        if impulse:
            x = [0]*6
            if i == rate//2:
                x[2] = BASE//2
        w.extend(b"".join(v.to_bytes(3, "little", signed=True) for v in x))
    wave(path, rate, w)
    return bytes(w)


def projection(data, f):
    # True independent DFT coefficient at the nominated frequency, not an
    # engine report, FFT-bin selection or approximate zero-crossing count.
    y = [v[0] for v in struct.iter_unpack("<6f", data)]
    return 2*abs(sum(v*cmath.exp(-math.tau*1j*f*i/SR) for i,v in enumerate(y)))/len(y)


def exact_phase(data):
    for left, right, third, fourth, fifth, sixth in struct.iter_unpack("<6f", data):
        assert left == -right and third == -fourth and fifth == -sixth


def proof(k, d):
    c = k.call
    def project(path, speed=1., source_in=0., pinned=True):
        c("new_project", width=64, height=64, fps=25)
        aid = c("import_media", path=str(path))["asset_id"]
        if pinned:
            c("pin_original_media", asset_ids=[aid])
        clip = c("add_audio_clip", asset_id=aid, start=0, duration=1., in_point=source_in)
        cid, tid = clip["clip_id"],clip["track_id"]
        if speed != 1:
            c("set_speed", clip_id=cid, speed=speed)
        graph = {"routes":[{"track_id":tid,"source":"native_5_1","pitch_conform":True}]}
        result = c("set_surround_mix", graph=graph)["graph"]
        assert strict_valid({"graph":result}, tools_schema(k,"set_surround_mix"))
        return cid,graph
    def master(name, **opts):
        path = d/f"{name}.wav"
        result = c("export_surround_float_master", path=str(path), **opts)
        data, _ = read(path)
        assert result["pcm_f32le_sha256"] == hashlib.sha256(data).hexdigest()
        return data,result
    results=[]
    for rate in (48000,96000):
        source = d/f"native-{rate}.wav"
        original=fixture(source,rate)
        complete=source.read_bytes()
        for speed in (24/25,25/24):
            cid,graph=project(source,speed,source_in=.1)
            m=f"{rate}-{speed}"
            pitch,a=master(m+"-pitch")
            assert len(pitch)==SR*24
            exact_phase(pitch)
            nominal=projection(pitch,200)
            shifted=projection(pitch,200*speed)
            assert abs(nominal-.25)<.0002 and shifted<.013,(rate,speed,nominal,shifted)
            detail=a["native_rate_conform"]["pitch_conform"]["reported_clips"][0]
            assert detail["source_rate"]==rate and detail["target_rate"]==48000
            assert detail["native_rate_conversion"]==("none" if rate==48000 else "rational_kaiser_128_f64_96_to_48k")
            crop,_=master(m+"-crop",start_frame=5,end_frame=15)
            assert crop==pitch[5*1920*24:15*1920*24]
            save=d/(m+".kimo");c("save_project",path=str(save))
            doc=json.loads(save.read_text());assert doc["kimo"]["schema_version"]==20
            doc["kimo"]["schema_version"]=19
            invalid=d/"old-reader.kimo";invalid.write_text(json.dumps(doc))
            refused(lambda:c("load_project",path=str(invalid)),"schema")
            c("load_project",path=str(save))
            reload,_=master(m+"-reload");assert reload==pitch
            tape=copy.deepcopy(graph)
            tape["routes"][0].pop("pitch_conform")
            tape["routes"][0]["tape_conform"]=True
            c("set_surround_mix",graph=tape)
            data,_=master(m+"-tape")
            measured_tape=projection(data,200*speed)
            assert abs(measured_tape-.25)<.002 and data!=pitch
            results.append(dict(rate=rate,speed=speed,nominal_projection=nominal,
                                unwanted_tape_projection=shifted,actual_tape_projection=measured_tape,
                                phase_exact=True,crop_exact=True,reload_exact=True))
        assert source.read_bytes()==complete
        if rate==48000:
            project(source)
            unity,_=master("unity")
            raw=b"".join(struct.pack("<f",int.from_bytes(original[i:i+3],"little",signed=True)/BASE)
                         for i in range(0,SR*18,3))
            assert unity==raw

    src=d/"native-48000.wav"
    cid,graph=project(src,.96)
    before=c("get_project")
    prior=d/"prior.wav";prior.write_bytes(b"prior deliverable");prior_bytes=prior.read_bytes()
    def deny(phrase):
        refused(lambda:c("export_surround_master",path=str(prior),overwrite=True),phrase)
        assert prior.read_bytes()==prior_bytes
    both=copy.deepcopy(graph);both["routes"][0]["tape_conform"]=True
    refused(lambda:c("set_surround_mix",graph=both),"excludes tape_conform")
    stereo=copy.deepcopy(graph);stereo["routes"][0]["source"]="stereo_mix"
    refused(lambda:c("set_surround_mix",graph=stereo),"native_5_1")
    assert c("get_project")==before
    c("set_speed",clip_id=cid,speed=.95);deny("exact 24/25")
    c("set_speed",clip_id=cid,speed=.96)
    c("trim_clip",clip_id=cid,in_point=1/SR);deny("exact retimed source-in")
    c("trim_clip",clip_id=cid,in_point=0)
    c("set_time_mode",clip_id=cid,mode="reverse");deny("forward constant")
    c("set_time_mode",clip_id=cid,mode="normal")
    c("move_clip",clip_id=cid,start=.5/SR);deny("timeline start")
    c("move_clip",clip_id=cid,start=0)
    # Digest mismatch despite equal size and restored timestamp.
    original=src.read_bytes();st=src.stat();bad=bytearray(original);bad[bad.index(b"data")+8]^=1
    src.write_bytes(bad);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
    deny("content identity mismatch")
    src.write_bytes(original)
    project(src,.96,pinned=False);deny("reviewed full original-media pin")
    # Genuine F32 source, including its fact chunk and reviewed negative
    # headroom sample; use an exact unity bypass to distinguish accidental
    # conversion to integer/normalized PCM.
    floating=d/"float-source.wav"
    frames=SR+1920
    raw=struct.pack("<6f",1.5,-1.5,.375,-.375,.125,-.125)*frames
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,6,SR,SR*24,24,32,22,32,0x60f,
                    bytes.fromhex("0300000000001000800000aa00389b71"))
    body=b"WAVEfmt "+struct.pack("<I",40)+fmt+b"fact"+struct.pack("<II",4,frames)+b"data"+struct.pack("<I",len(raw))+raw
    floating.write_bytes(b"RIFF"+struct.pack("<I",len(body))+body)
    project(floating,1.)
    floats,_=master("unity-float-headroom")
    assert floats==raw[:SR*24]
    corrupt=bytearray(floating.read_bytes());off=corrupt.index(b"data")+8
    struct.pack_into("<f",corrupt,off,float("nan"))
    damaged=d/"nonfinite.wav";damaged.write_bytes(corrupt)
    project(damaged,1.);deny("nonfinite")
    pulse=d/"isolated-pulse.wav";fixture(pulse,48000,impulse=True)
    project(pulse,.96);deny("isolated hard transient")
    c("set_surround_mix",graph=None)
    refused(lambda:c("export_surround_master",path=str(prior),overwrite=True,routes=graph["routes"]),"requires a saved surround graph")
    assert prior.read_bytes()==prior_bytes
    print(json.dumps({"synthetic_tone_hz":200,"frames_per_fixture":SR,"fixtures":results,
                      "unity_exact":True,"float_source_headroom_exact":True,"refusals_preserve_prior":True,"isolated_transient_refused":True}))


if __name__=="__main__":
    exe=Path(os.environ.get("KIMO_BIN",ROOT/"target/release/kimo-mcp")).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-native-pitch-") as tmp,Kimo(str(exe),timeout=240) as k:
        proof(k,Path(tmp))

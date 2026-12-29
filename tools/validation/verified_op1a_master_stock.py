"""Actual native W39 Kimo picture print -> BBC BMX OP1a and independent oracle.

Inputs are controlled reviewed intended display-linear derivatives of two
licensed CC0 stock videos, transparent-free technical charts and exact
authored PCM sample controls. No protected music, no camera acquisition claim.
"""
import argparse
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import wave
import xml.etree.ElementTree as ET

import numpy as np
import OpenEXR
from PIL import Image,ImageDraw
from managed_native_aperture import MT_SHA,STOCK_SHA
from managed_native_vfr_stock import REC709,settings
from managed_vfr_creative_stock import checked_refusal
from verified_vfr_stock import Kimo,file_sha

W,H=1920,1080
PIX=W*H
FEED=PIX*4
VC3=917504
START,N=12,5
APF=1920
PROFILE="reviewed_rec709_100nit_ideal_black_bt1886"
ROLE="stereo_FL_FR"
NS={"b":"http://bbc.co.uk/rd/bmx/201312"}
def digest(b):return hashlib.sha256(b).hexdigest()
def tc(f):
    f+=25*3600+START
    return f"{f//90000:02}:{f//1500%60:02}:{f//25%60:02}:{f%25:02}"

def tools(a):
    for name,path in (("KIMO_OP1A_BMX_WRITER",a.bmx_writer),("KIMO_OP1A_BMX_READER",a.bmx_reader),("KIMO_OP1A_FFMPEG",a.ffmpeg)):
        p=path.resolve();os.environ[name]=str(p);os.environ[name+"_SHA256"]=file_sha(p)

def stock(path):
    rgb=subprocess.check_output(["ffmpeg","-v","error","-nostdin","-threads","1","-i",str(path),"-an",
        "-vf",f"scale={W}:{H}:flags=lanczos:in_range=tv:in_color_matrix=bt709:out_range=pc",
        "-filter_threads","1","-frames:v","1","-pix_fmt","rgb48le","-threads:v","1","-f","rawvideo","-"])
    e=np.frombuffer(rgb,"<u2").reshape(H,W,3).astype(np.float64)/65535.
    # Explicit authoring of safe display intent, not an implicit scene ODT.
    # Reserve signal-domain headroom for lossy 185x: no decoded clip clamp.
    return np.power(.10+.80*e,2.4).astype(np.float32)

def chart():
    xx=np.linspace(.12,.88,W,dtype=np.float64)[None,:];yy=np.linspace(.15,.85,H,dtype=np.float64)[:,None]
    r=np.broadcast_to(xx,(H,W));g=np.broadcast_to(yy,(H,W));b=.50+.19*np.sin(np.arange(W,dtype=float)[None,:]*.025+np.arange(H,dtype=float)[:,None]*.02)
    return np.power(np.stack([r,g,b],axis=-1),2.4).astype(np.float32)

def write_still(p,rgb,alpha=1.):
    assert rgb.shape==(H,W,3)
    a=np.full((H,W,4),alpha,dtype="<f4");a[...,:3]=rgb
    with p.open("xb") as f:
        f.write(b"KIMOPX01"+struct.pack("<II",W,H));f.write(a.tobytes())

def read_exr(p,i):
    with OpenEXR.File(str(p),separate_channels=True) as f:
        c=f.channels();h=f.header();assert set(c)==set("RGBA") and all(v.pixels.dtype==np.float32 for v in c.values())
        assert h["kimoTimelineFrame"]==START+i and h["kimoTimelineSeconds"]==(START+i)/25 and h["kimoProjectFps"]==25
        assert h["kimoAlphaMode"]=="straight" and h["whiteLuminance"]==100. and h["pixelAspectRatio"]==1.
        np.testing.assert_allclose(h["chromaticities"],REC709.ravel(),atol=1e-6,rtol=0)
        return np.stack([c[k].pixels.copy() for k in "RGBA"],axis=-1)

def author_pictures(k,out,mount,speed):
    src=out/"source-stills";src.mkdir()
    # Complete native Float32 inputs, not upscaled source claims.
    versions=[("mount",lambda:stock(mount)),("speedboat",lambda:stock(speed)),("chart",chart),
              ("black",lambda:np.zeros((H,W,3),np.float32)),("white",lambda:np.ones((H,W,3),np.float32))]
    rows=[];paths=[]
    for name,make in versions:
        p=src/(name+".kimopx");write_still(p,make());paths.append(p);rows.append({"file":p.name,"sha256":file_sha(p)})
    def setup():
        k.call("new_project",width=W,height=H,fps=25,render_quality="current")
        k.call("project_set",auto_motion_blur=0)
        k.call("set_color_pipeline",settings=settings(0))
        return k.call("add_track")["track_id"]
    tr=setup();ids=[]
    for i,p in enumerate(paths):
        aid=k.call("import_media",path=str(p))["asset_id"];ids.append(aid)
        k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=(START+i)/25,duration=1/25)
    k.call("pin_original_media",asset_ids=ids)
    print("Five reviewed source stills fully pinned; rendering actual 1080p25 float print",flush=True)
    picture=out/"picture-print"
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(picture),start_frame=START,frame_count=N,alpha_mode="straight")
    assert r["manifest_sha256"]==file_sha(picture/"manifest.json")
    project=out/"native-picture.kimo";k.call("save_project",path=str(project));print("Actual native Float32 print saved",flush=True)
    m=json.loads((picture/"manifest.json").read_text());assert m["start_frame"]==START and m["frame_count"]==N
    for p,row,i in zip(paths,m["frames"],range(N),strict=True):
        a=read_exr(picture/row["file"],i)
        raw=np.memmap(p,dtype="<f4",mode="r",offset=16,shape=(H,W,4))
        np.testing.assert_array_equal(a,raw);del raw
    # One independently rendered unrepresentable highlight/transparent
    # picture print. The actual native authoring is legal upstream; broadcast
    # mastering must explicitly refuse, not clip or black-fill it.
    bad=src/"unrepresentable.kimopx";rgb=np.full((H,W,3),.25,dtype=np.float32);rgb[177,247,0]=np.float32(1.001)
    write_still(bad,rgb);tr=setup();aid=k.call("import_media",path=str(bad))["asset_id"]
    k.call("add_clip",track_id=tr,source_type="media",asset_id=aid,start=START/25,duration=1/25)
    br=out/"overrange-picture";k.call("export_scene_linear_exr_sequence",dest_dir=str(br),start_frame=START,frame_count=1,alpha_mode="straight")
    return picture,m,rows,br

def pcm(count,silent=False):
    t=np.arange(count*APF,dtype=np.int64)
    if silent:a=np.zeros((len(t),2),dtype=np.int64)
    else:
        l=(t*104729+137)%(2**24)-2**23
        r=(t*17389+7907)%(2**24)-2**23
        # Independently detectable entire silence regions and integer rails.
        l[APF:2*APF]=0;r[2*APF:3*APF]=0
        l[0]=-8388608;r[0]=8388607
        a=np.stack([l,r],axis=1)
    u=a.astype(np.uint32);q=np.stack([u&255,(u>>8)&255,(u>>16)&255],axis=-1).astype("u1")
    return q

def wav(path,q,rate=48000,bits=24):
    with wave.open(str(path),"wb") as p:
        p.setnchannels(2);p.setframerate(rate);p.setsampwidth(bits//8)
        p.writeframes(q.tobytes())

def args(picture,audio,dest,**extra):
    x=dict(picture_directory=str(picture),picture_manifest_sha256=file_sha(picture/"manifest.json"),
        audio_path=str(audio),audio_sha256=file_sha(audio),audio_record_start_frame=START,input_profile=PROFILE,audio_role=ROLE,
        record_zero_timecode="01:00:00:00",dest_dir=str(dest))
    return dict(x,**extra)

def yuv_oracle(a):
    # Full vector independent implementation. Each output YUV10 code is
    # measured from the official SDK's actual Kimo native source.
    x=np.power(a[...,:3].astype(np.float64),1./2.4)
    l=.2126*x[...,0]+.7152*x[...,1]+.0722*x[...,2]
    cb=(x[...,2]-l)/(2*(1-.0722));cr=(x[...,0]-l)/(2*(1-.2126))
    def chroma(c):
        padded=np.pad(c,((0,0),(1,1)),mode="edge")
        return (padded[:,:W]+2*padded[:,1:1+W]+padded[:,2:2+W])[:,::2]/4.
    return [np.rint(64.+876.*l).astype("<u2"),np.rint(512.+896.*chroma(cb)).astype("<u2"),np.rint(512.+896.*chroma(cr)).astype("<u2")]

def klvs(path):
    data=path.read_bytes();at=0;rows=[]
    while at<len(data):
        o=at;k=data[at:at+16].hex();at+=16;tag=data[at];at+=1
        assert tag==0x83;n=int.from_bytes(data[at:at+3],"big");at+=3
        assert at+n<=len(data);rows.append((o,k,data[at:at+n]));at+=n
    assert at==len(data);return rows

def verify(engine,picture,m,q,dest,bmx,ff):
    master=dest/"master.mxf";r=json.loads((dest/"manifest.json").read_text())
    assert r["file_sha256"]==file_sha(master) and r["file_bytes"]==master.stat().st_size
    assert r["edit_units"]==len(q)//APF and r["picture_record_start_frame"]==START
    assert r["material_start_timecode"]==tc(0);assert r["audio_contract"]["sample_frames"]==len(q)
    assert r["audio_contract"]["source_pcm24_interleaved_sha256"]==digest(q.tobytes())
    assert r["audio_contract"]["FL_pcm24_sha256"]==digest(q[:,0,:].tobytes()) and r["audio_contract"]["FR_pcm24_sha256"]==digest(q[:,1,:].tobytes())
    # Independently parse actual SDK metadata and exact complete essence.
    xml=subprocess.check_output([str(bmx),"--log-level","2","--check-complete","--check-end","--read-ess","--mca-detail","-i","--info-format","xml",str(master)])
    root=ET.fromstring(xml);clip=root.find("b:clip",NS);assert clip.findtext("b:edit_rate",namespaces=NS)=="25/1"
    assert clip.find("b:duration",NS).get("count")==str(len(q)//APF)
    assert clip.findtext("b:start_timecodes/b:material",namespaces=NS)==tc(0)
    tracks=clip.findall("b:tracks/b:track",NS);assert len(tracks)==3
    groups=[]
    for t,role in zip(tracks[1:],("chL","chR")):
        sd=t.find("b:sound_descriptor",NS);assert sd.findtext("b:bits_per_sample",namespaces=NS)=="24"
        assert sd.findtext("b:channel_count",namespaces=NS)=="1" and sd.findtext("b:sampling_rate",namespaces=NS)=="48000/1"
        assert sd.findtext("b:mca_labels/b:channel_summary",namespaces=NS)==role
        groups.append(sd.findtext("b:mca_labels/b:channels/b:channel/b:labels/b:channel_label/b:sg_link_id",namespaces=NS))
    assert groups[0] and groups[0]==groups[1];assert root.findtext("b:checks/b:is_complete",namespaces=NS)=="true"
    assert root.findtext("b:checks/b:last_frame",namespaces=NS)=="true"
    # Independent FFmpeg stream metadata and complete actual raster decode.
    probe=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(master)]))["streams"]
    assert len(probe)==3;v=probe[0]
    for key,value in {"codec_name":"dnxhd","profile":"DNXHD","width":W,"height":H,"pix_fmt":"yuv422p10le","bits_per_raw_sample":"10","color_range":"tv","color_space":"bt709","color_transfer":"bt709","color_primaries":"bt709","time_base":"1/25","duration_ts":len(q)//APF}.items():
        assert v[key]==value,(key,v[key],value)
    for i,t in enumerate(probe[1:]):
        assert (t["codec_name"],t["sample_rate"],t["channels"],t["bits_per_raw_sample"],t["time_base"],t["duration_ts"])==("pcm_s24le","48000",1,"24","1/48000",len(q))
        native=subprocess.check_output([str(ff),"-v","error","-nostdin","-i",str(master),"-map",f"0:a:{i}","-vn","-c:a","pcm_s24le","-f","s24le","-"])
        assert native==q[:,i,:].tobytes(),("PCM word mismatch",i)
    raw=subprocess.check_output([str(ff),"-v","error","-nostdin","-threads","2","-i",str(master),"-map","0:v:0","-an","-pix_fmt","yuv422p10le","-threads:v","2","-f","rawvideo","-"])
    assert len(raw)==FEED*len(q)//APF
    results=[]
    for i,row in enumerate(r["frames"]):
        a=read_exr(picture/m["frames"][i]["file"],i);assert np.all(a[...,3]==1)
        assert digest(a.astype("<f4").tobytes())==row["working_rgba_f32le_sha256"]
        ref=yuv_oracle(a);refbytes=b"".join(x.tobytes() for x in ref)
        assert digest(refbytes)==row["feed_yuv422p10le_sha256"],("independent native source code mismatch",i)
        b=raw[i*FEED:(i+1)*FEED];assert digest(b)==row["decoded_yuv422p10le_sha256"],("actual container decoded frame mismatch",i)
        words=np.frombuffer(b,"<u2");got=[words[:PIX].reshape(H,W),words[PIX:PIX+PIX//2].reshape(H,W//2),words[PIX+PIX//2:].reshape(H,W//2)]
        metrics=[]
        for name,want,actual,measured,hi in zip(("Y","Cb","Cr"),ref,got,row["quality"],(940,960,960)):
            err=actual.astype(np.int32)-want.astype(np.int32);rmse=float(np.sqrt(np.mean(err.astype(np.float64)**2)));peak=int(np.max(abs(err)))
            assert actual.min()>=64 and actual.max()<=hi
            assert measured["component"]==name and measured["words"]==actual.size and abs(measured["rmse_codes"]-rmse)<1e-10 and measured["max_abs_codes"]==peak
            assert measured["min_code"]==actual.min() and measured["max_code"]==actual.max()
            metrics.append({"component":name,"words":int(actual.size),"rmse_codes":rmse,"max_abs_codes":peak,"min":int(actual.min()),"max":int(actual.max())})
        results.append({"frame":row["source_frame"],"source_feeder_sha256":digest(refbytes),"decoded_yuv_sha256":digest(b),"measured":metrics})
        del a,ref,got,words
    # Separate physical file inspection, not the author or reader's report:
    # every actual picture and PCM KLV and actual CBE/RIP exact offsets.
    kl=klvs(master);pic=[(o,b) for o,k,b in kl if k=="060e2b34010201010d01030115010c00"]
    left=[(o,b) for o,k,b in kl if k=="060e2b34010201010d01030116020100"]
    right=[(o,b) for o,k,b in kl if k=="060e2b34010201010d01030116020101"]
    assert len(pic)==len(left)==len(right)==len(q)//APF
    assert b"".join(v for _,v in left)==q[:,0,:].tobytes() and b"".join(v for _,v in right)==q[:,1,:].tobytes()
    assert [o for o,_ in pic]==r["physical"]["picture_klv_offsets"] and [o for o,_ in left]==r["physical"]["left_klv_offsets"] and [o for o,_ in right]==r["physical"]["right_klv_offsets"]
    for (_,native),row in zip(pic,r["frames"],strict=True):
        assert len(native)==VC3 and int.from_bytes(native[40:44],"big")==1235 and native[33]>>5==2
        assert digest(native)==row["vc3_sha256"]
    assert digest(b"".join(b for _,b in pic))==r["encoded_vc3_sha256"]
    index=next(v for _,k,v in kl if k=="060e2b34025301010d01020101100100")
    tags={};o=0
    while o<len(index):
        t,n=struct.unpack_from(">HH",index,o);o+=4;tags[t]=index[o:o+n];o+=n
    assert int.from_bytes(tags[0x3f05],"big")==VC3+2*APF*3+60 and int.from_bytes(tags[0x3f0d],"big")==len(q)//APF
    delta=tags[0x3f09];assert struct.unpack(">II",delta[:8])==(3,6)
    assert [int.from_bytes(delta[10+6*i:14+6*i],"big") for i in range(3)]==[0,VC3+20,VC3+APF*3+40]
    rip=kl[-1][2];assert kl[-1][1]=="060e2b34020501010d01020101110100"
    assert [int.from_bytes(rip[i+4:i+12],"big") for i in range(0,len(rip)-4,12)]==r["physical"]["physical_partition_offsets"]
    return {"master_sha256":file_sha(master),"manifest_sha256":file_sha(dest/"manifest.json"),"sdk_version":root.findtext("b:application/b:lib_version",namespaces=NS),
        "mca_group":groups[0],"physical_index_units":len(pic),"exact_pcm24_words":len(q)*2,"complete_decoded":results,
        "physical_mxf_bytes":master.stat().st_size,"source_file_sha256s":[f["sha256"] for f in m["frames"]]}

def panel(out,master,picture,m,report,ff):
    # Display-only panel: actual decoded MXF frame via FFmpeg and actual
    # native source EXR, plus measured plane quality. Not a render path.
    raw=subprocess.check_output([str(ff),"-v","error","-nostdin","-i",str(master),"-map","0:v:0","-frames:v","2",
        "-vf","scale=480:270:flags=lanczos:in_color_matrix=bt709:in_range=tv:out_range=pc","-pix_fmt","rgb24","-threads:v","1","-f","rawvideo","-"])
    got=np.frombuffer(raw,"u1").reshape(2,270,480,3)
    image=Image.new("RGB",(1240,640),(16,20,28));draw=ImageDraw.Draw(image)
    for i,name in enumerate(("CC0 Mount Hood","CC0 speedboat")):
        a=read_exr(picture/m["frames"][i]["file"],i)
        # Intended ideal black display inverse; screenshot code only.
        x=np.rint(np.power(a[...,:3],1./2.4)*255).astype("u1")
        y=12+i*303
        image.paste(Image.fromarray(x).resize((480,270),Image.Resampling.LANCZOS),(12,y))
        image.paste(Image.fromarray(got[i]),(507,y))
        rr=report["complete_decoded"][i]["measured"]
        draw.text((12,y+277),name+" | actual Kimo native print",fill="white")
        draw.text((507,y+277),"Actual VC-3 OP1a decoded | 10 bit",fill="white")
        draw.multiline_text((1000,y+35),"Native decoded error (codes)\n"+"\n".join(f"{q['component']}: {q['rmse_codes']:.3f} RMS / {q['max_abs_codes']} max" for q in rr)+"\n\nFL/FR PCM24 exact\n25 fps | MCA stereo\nPhysical CBE index verified",fill="white",spacing=8)
    draw.text((12,622),"Reviewed intended display-linear CC0 stock derivatives; 1920×1080p25 VC-3 185x; lossy picture, exact PCM24. Display-only contact.",fill="white")
    image.save(out/"native-op1a-stock-proof.png")

def negatives(k,out,picture,m,audio,q,bad,master):
    r={}
    def case(name,reason,**kwargs):
        dest=out/("refused-"+name);x=args(picture,audio,dest,**kwargs)
        r[name]=checked_refusal(k,"export_verified_op1a_master",reason,**x)
        if "dest_dir" not in kwargs:assert not dest.exists()
    case("manifest_sha","full content identity",picture_manifest_sha256="0"*64)
    case("audio_sha","full content identity",audio_sha256="0"*64)
    case("record_clock","record start must equal",audio_record_start_frame=START+1)
    case("drop_frame","non-drop",record_zero_timecode="01:00:00;00")
    case("day_wrap","timecode range crosses",record_zero_timecode="23:59:59:10")
    case("work_budget","staged work",max_work_mib=128)
    before=file_sha(master/"master.mxf")
    case("occupied","already exists",dest_dir=str(master))
    assert file_sha(master/"master.mxf")==before
    badwav=out/"wrong-length.wav";wav(badwav,q[:-1])
    case("length","exact 1920",audio_path=str(badwav),audio_sha256=file_sha(badwav))
    badrate=out/"wrong-rate.wav";wav(badrate,q,rate=44100)
    case("sample_rate","native 48k stereo",audio_path=str(badrate),audio_sha256=file_sha(badrate))
    # A BWF acquisition reference is not silently discarded by detached print.
    fake=out/"unreviewed-bwf.wav";b=bytearray(audio.read_bytes());v=b"bext"+struct.pack("<I",602)+b"\0"*602;b[36:36]=v;struct.pack_into("<I",b,4,len(b)-8);fake.write_bytes(b)
    case("bwf","BWF time-reference",audio_path=str(fake),audio_sha256=file_sha(fake))
    small=out/"one-frame.wav";wav(small,q[:APF])
    case("overrange","no hidden HDR clipping",picture_directory=str(bad),picture_manifest_sha256=file_sha(bad/"manifest.json"),audio_path=str(small),audio_sha256=file_sha(small))
    case("quality","quality gate exceeded",max_component_rmse_codes=.01)
    source=picture/m["frames"][0]["file"];source_hash=file_sha(source);st=source.stat()
    with source.open("r+b") as f:f.seek(-1,2);last=f.read(1);f.seek(-1,2);f.write(bytes([last[0]^1]))
    os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:case("same_stat_picture","full content identity")
    finally:
        with source.open("r+b") as f:f.seek(-1,2);f.write(last)
        os.utime(source,ns=(st.st_atime_ns,st.st_mtime_ns))
    assert file_sha(source)==source_hash
    # Probe wrong explicit clock in a newly rehashed manifest without
    # forging actual native EXR tags.
    mp=picture/"manifest.json";original=mp.read_bytes();badm=deepcopy(m);badm["frames"][0]["time_seconds"]+=.001
    mp.write_text(json.dumps(badm))
    try:case("manifest_clock","frame clock")
    finally:mp.write_bytes(original)
    if os.name!="nt":
        saved=source.with_suffix(".exact-offline");source.rename(saved);os.mkfifo(source)
        try:case("picture_fifo","regular nonsymlink")
        finally:source.unlink();saved.rename(source)
        audio_saved=audio.with_suffix(".exact-offline");audio.rename(audio_saved);audio.symlink_to(audio_saved)
        try:
            # Do not compute a new digest of symlink input; exact original
            # digest remains the reviewed identity.
            case("audio_symlink","regular nonsymlink",audio_sha256=file_sha(audio_saved))
        finally:audio.unlink();audio_saved.rename(audio)
    assert file_sha(source)==source_hash and mp.read_bytes()==original
    return r

def additional_refusals(k,out,picture,m,audio,master):
    r={};original=picture/m["frames"][0]["file"];osh=file_sha(original);ash=file_sha(audio);prev=file_sha(master/"master.mxf")
    def case(name,reason,**x):
        dest=out/("refused-extra-"+name)
        base=args(picture,audio,dest,**x)
        r[name]=checked_refusal(k,"export_verified_op1a_master",reason,**base)
        if "dest_dir" not in x:assert not dest.exists()
    backup=original.with_suffix(".exact-offline");original.rename(backup)
    with original.open("wb") as f:f.truncate((64<<20)+1)
    try:case("oversized_picture","byte extent or SHA outside bound")
    finally:original.unlink();backup.rename(original)
    st=audio.stat()
    with audio.open("r+b") as f:f.seek(-1,2);last=f.read(1);f.seek(-1,2);f.write(bytes([last[0]^1]))
    os.utime(audio,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:case("same_stat_audio","full content identity",audio_sha256=ash)
    finally:
        with audio.open("r+b") as f:f.seek(-1,2);f.write(last)
        os.utime(audio,ns=(st.st_atime_ns,st.st_mtime_ns))
    if os.name!="nt":
        # Leave prior destination reachable through a competing symlink.
        dest=out/"refused-extra-destination-link";dest.symlink_to(master,target_is_directory=True)
        try:case("destination_symlink","already exists",dest_dir=str(dest))
        finally:dest.unlink()
        alias=out/"source-picture-link";alias.symlink_to(picture,target_is_directory=True)
        try:case("picture_directory_symlink","real nonsymlink",picture_directory=str(alias))
        finally:alias.unlink()
        audio_backup=audio.with_suffix(".exact-offline");audio.rename(audio_backup);os.mkfifo(audio)
        try:
            dest=out/"refused-extra-audio-fifo"
            x=dict(picture_directory=str(picture),picture_manifest_sha256=file_sha(picture/"manifest.json"),
                audio_path=str(audio),audio_sha256=ash,audio_record_start_frame=START,input_profile=PROFILE,audio_role=ROLE,
                record_zero_timecode="01:00:00:00",dest_dir=str(dest))
            r["audio_fifo"]=checked_refusal(k,"export_verified_op1a_master","regular nonsymlink",**x)
            assert not dest.exists()
        finally:audio.unlink();audio_backup.rename(audio)
    assert file_sha(original)==osh and file_sha(audio)==ash and file_sha(master/"master.mxf")==prev
    return r

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("engine","mount","speedboat","out","bmx-writer","bmx-reader","ffmpeg"):ap.add_argument("--"+n,type=Path,required=True)
    ap.add_argument("--first-pass",action="store_true",help="skip second all-silent duplicate authoring only")
    a=ap.parse_args();tools(a)
    a.engine=a.engine.resolve();a.ffmpeg=a.ffmpeg.resolve();a.bmx_reader=a.bmx_reader.resolve()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    assert file_sha(a.mount)==MT_SHA and file_sha(a.speedboat)==STOCK_SHA
    with Kimo(str(a.engine)) as k:
        picture,m,authored,bad=author_pictures(k,out,a.mount,a.speedboat)
        q=pcm(N);audio=out/"reviewed-pcm24.wav";wav(audio,q)
        dest=out/"master"
        ret=k.call("export_verified_op1a_master",**args(picture,audio,dest));assert ret["manifest_sha256"]==file_sha(dest/"manifest.json")
        report={"engine_sha256":file_sha(a.engine),"picture_authorings":authored,"picture_manifest_sha256":file_sha(picture/"manifest.json"),
            "source_credit":"CC0 Mount Hood (Pastelitodepapa), speedboat (bellergy); reviewed intended-display derivatives, exact authored PCM technical signal",
            "openexr_sdk":OpenEXR.__version__,"native":verify(a.engine,picture,m,q,dest,a.bmx_reader,a.ffmpeg)}
        panel(out,dest/"master.mxf",picture,m,report["native"],a.ffmpeg);print("Actual native master and complete independent picture/audio oracle passed",flush=True)
        if not a.first_pass:
            silent=out/"silent-pcm24.wav";z=pcm(N,True);wav(silent,z);sd=out/"silent-master"
            k.call("export_verified_op1a_master",**args(picture,silent,sd));report["all_silent"]=verify(a.engine,picture,m,z,sd,a.bmx_reader,a.ffmpeg);print("All-silent complete exact PCM master passed",flush=True)
        report["refusals"]=negatives(k,out,picture,m,audio,q,bad,dest)
        report["additional_refusals"]=additional_refusals(k,out,picture,m,audio,dest)
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))
if __name__=="__main__":main()

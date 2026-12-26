"""Authored surround delivery checks real quantized PCM against FFmpeg EBU R128.
All inputs are original deterministic test tones, no borrowed recordings.
"""
import json,math,os,re,struct,subprocess,sys,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,refused,source as marker_source,pcm as marker_pcm,TICK

RATE=48000
BASE=1<<23
N=RATE*13//4

def source(path,frames,sample):
    # Exact 24-bit extensible 5.1(side), with no reinterpretation/upmix.
    data=bytearray(frames*18)
    for i in range(frames):
        for ch,v in enumerate(sample(i)):
            q=round(v*BASE)
            at=i*18+3*ch;data[at:at+3]=q.to_bytes(3,"little",signed=True)
    guid=bytes.fromhex("0100000000001000800000aa00389b71")
    fmt=struct.pack("<HHIIHHHHI16s",0xfffe,6,RATE,RATE*18,18,24,22,24,0x60f,guid)
    path.write_bytes(b"RIFF"+struct.pack("<I",60+len(data))+b"WAVEfmt "+
                     struct.pack("<I",40)+fmt+b"data"+struct.pack("<I",len(data))+data)

def decode(path):
    return subprocess.check_output(["ffmpeg","-v","error","-i",str(path),"-map","0:a:0","-c:a","pcm_s24le","-f","s24le","-"])

def sample_peak_db(data):
    peaks=[0]*6
    for i in range(0,len(data),3):
        ch=(i//3)%6;peaks[ch]=max(peaks[ch],abs(int.from_bytes(data[i:i+3],"little",signed=True)))
    return [20*math.log10(p/BASE) if p else None for p in peaks]

def ffmpeg_meter(path):
    p=subprocess.run(["ffmpeg","-nostdin","-hide_banner","-v","info","-i",str(path),
                      "-af","ebur128=peak=true:framelog=verbose","-f","null","-"],
                     capture_output=True,text=True,check=True)
    result=p.stderr[p.stderr.rindex("Summary:"):]
    integrated=float(re.search(r"\bI:\s*([-+]?\d+(?:\.\d+)?)\s+LUFS",result).group(1))
    peak=float(re.search(r"True peak:\s*Peak:\s*([-+]?\d+(?:\.\d+)?)",result).group(1))
    return integrated,peak

def close(a,b,tolerance):
    assert abs(a-b)<=tolerance,(a,b,tolerance)

def proof(k,d):
    c=k.call
    def program(path,frames):
        c("new_project",width=64,height=64,fps=24)
        a=c("import_media",path=str(path))["asset_id"]
        tid=c("add_audio_clip",asset_id=a,start=0,duration=frames/RATE)["track_id"]
        c("set_surround_mix",graph={"routes":[{"track_id":tid,"source":"native_5_1"}]})
    def wave_frame(i):
        # Taper both boundaries, avoiding unrelated discontinuity overshoots
        # while checking independent front, center, LFE and surround energy.
        taper=min(1.,i/960,(N-1-i)/960)
        return [taper*a*math.sin(math.tau*f*i/RATE) for a,f in [
            (0.025,1000),(0.018,1200),(0.013,800),(0.12,200),(0.010,500),(0.017,600)]]
    tone=d/"tone.wav";source(tone,N,wave_frame);program(tone,N)
    before=c("inspect_surround_mix")
    raw=d/"raw.wav"
    result=c("export_surround_master",path=str(raw),delivery={"mode":"analyze"})
    m=result["delivery"]["measurements"];data=decode(raw)
    assert m["sample_frames"]==N and len(data)==N*18
    for a,b in zip(m["sample_peak_dbfs_per_channel"],sample_peak_db(data)):close(a,b,1e-10)
    fi,fp=ffmpeg_meter(raw)
    close(m["integrated_lufs"],fi,.10);close(m["true_peak_dbtp"],fp,.20)
    assert m["true_peak_dbtp"]>=m["sample_peak_dbfs"]
    assert m["max_short_term_lufs"] is not None and not m["loudness_range_recommended"]
    # LFE exceeds other individual peak channels, yet does not contribute
    # its K-filtered energy to programme loudness.
    assert m["true_peak_dbtp_per_channel"][3]==m["true_peak_dbtp"]
    checked=d/"checked.wav"
    c("export_surround_master",path=str(checked),delivery={"mode":"verify","target_lufs":m["integrated_lufs"],"tolerance_lu":.02,"max_true_peak_dbtp":-1})
    assert decode(checked)==data
    prior=checked.read_bytes()
    refused(lambda:c("export_surround_master",path=str(checked),overwrite=True,delivery={"mode":"verify","target_lufs":-12,"max_true_peak_dbtp":-1}),"target not met")
    assert checked.read_bytes()==prior
    normalized=d/"normalized.wav"
    normalized_report=c("export_surround_master",path=str(normalized),
                         delivery={"mode":"normalize_gain","target_lufs":-23,"max_true_peak_dbtp":-1,"tolerance_lu":.05})["delivery"]
    assert normalized_report["target_met"] and normalized_report["gain_db"]>0
    measured=normalized_report["measurements"];nd=decode(normalized)
    close(measured["integrated_lufs"],-23,.05);assert measured["true_peak_dbtp"]<=-1
    fi2,fp2=ffmpeg_meter(normalized)
    close(measured["integrated_lufs"],fi2,.10);close(measured["true_peak_dbtp"],fp2,.20)
    # One common post-master gain, no hidden per-channel limiter.
    g=10**(normalized_report["gain_db"]/20)
    assert len(nd)==len(data)
    for a,b in zip(range(0,len(data),3),range(0,len(nd),3)):
        x=int.from_bytes(data[a:a+3],"little",signed=True)
        y=int.from_bytes(nd[b:b+3],"little",signed=True)
        assert abs(y-x*g)<=1.6,(a,x,y,g)
    alias=d/"alias.wav"
    c("export_audio_as",path=str(alias),channels=6,normalize_lufs=-23,true_peak=-1)
    assert decode(alias)==nd
    assert c("inspect_surround_mix")==before

    # Boundary: true peak reconstruction exceeds only the SAMPLE peak at the
    # last two input samples. Flush the FIR without padding programme loudness.
    tail=d/"tail.wav";nt=RATE//2
    source(tail,nt,lambda i:[0.,0.,0.,0.7 if i>=nt-2 else 0.,0.,0.])
    program(tail,nt)
    result=c("export_surround_master",path=str(d/"tail-print.wav"),delivery={"mode":"analyze"})["delivery"]["measurements"]
    assert result["integrated_lufs"] is None and result["sample_frames"]==nt
    source_level=round(.7*BASE)/BASE
    expected=20*math.log10(source_level*10198/8192)
    close(result["true_peak_dbtp_per_channel"][3],expected,1e-10)
    assert result["sample_peak_dbfs"]<-3 and result["true_peak_dbtp"]>-2
    refused(lambda:c("export_surround_master",path=str(checked),overwrite=True,delivery={"mode":"verify","max_true_peak_dbtp":-2}),"target not met")
    assert checked.read_bytes()==prior
    refused(lambda:c("export_surround_master",path=str(checked),overwrite=True,delivery={"mode":"normalize_gain","target_lufs":-23}),"gated")
    assert checked.read_bytes()==prior

    # A valid common gain can lift an originally sub-absolute-gate programme.
    # The former initial-loudness requirement erroneously refused this print.
    quiet=d/"quiet.wav"
    source(quiet,RATE,lambda i:[.00025*math.sin(math.tau*1000*i/RATE),0.,0.,0.,0.,0.])
    program(quiet,RATE)
    raised=d/"raised.wav"
    quiet_report=c("export_surround_master",path=str(raised),delivery={
        "mode":"normalize_gain","target_lufs":-54,"tolerance_lu":.02,"max_true_peak_dbtp":-1
    })["delivery"]
    assert quiet_report["before_normalization"]["integrated_lufs"] is None
    assert quiet_report["target_met"] and 18 < quiet_report["gain_db"] < 24
    close(quiet_report["measurements"]["integrated_lufs"],-54,.02)
    close(ffmpeg_meter(raised)[0],-54,.10)

    # A bright final transient/LFE peak and very quiet dialogue cannot hit a
    # loudness target with one uniform gain while preserving the peak ceiling.
    hard=d/"infeasible.wav"
    source(hard,RATE,lambda i:[.008*math.sin(math.tau*1000*i/RATE),0.,0.,.99 if i==RATE-1 else 0.,0.,0.])
    program(hard,RATE)
    refused(lambda:c("export_surround_master",path=str(checked),overwrite=True,delivery={"mode":"normalize_gain","target_lufs":-23,"max_true_peak_dbtp":-1}),"cannot meet both")
    assert checked.read_bytes()==prior
    # Crossing the editorial + sound-print lanes: persistent dual-system
    # link moves by 5 NTSC frames (8008 samples), including a start value
    # authored as n/48000 that rounds back to *less* than n in binary64.
    # Both the isolated stereo ingress and range meters must preserve the
    # original exact source-origin PCM, not silently floor to sample n-1.
    fps=30000/1001
    c("new_project",width=64,height=64,fps=fps)
    picture=d/"link-picture.mkv"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i",
                    "color=black:s=64x64:r=30000/1001:d=2","-c:v","ffv1",str(picture)],check=True)
    pic_asset=c("import_media",path=str(picture))["asset_id"]
    pic_track=c("add_track")["track_id"]
    pic=c("add_clip",track_id=pic_track,source_type="media",asset_id=pic_asset,
          start=30/fps,duration=15/fps)["clip_id"]
    c("set_audio",clip_id=pic,mute=True)
    stereo=d/"linked-stereo.wav"
    marks=[(5003,0,1234567),(12000,1,-765432)]
    marker_source(stereo,2,marks)
    sound_asset=c("import_media",path=str(stereo))["asset_id"]
    initial=next(i for i in range(48000,49000) if i/RATE*RATE<i)
    sound=c("add_audio_clip",asset_id=sound_asset,start=initial/RATE,duration=24024/RATE,
            in_point=37/RATE)
    group=c("link_av_clips",picture_clip_id=pic,audio_clip_ids=[sound["clip_id"]])["group_id"]
    for _ in range(5):
        c("edit_linked_av",group_id=group,kind="move",delta_frames=1)
    c("set_surround_mix",graph={"routes":[{"track_id":sound["track_id"],"source":"stereo_mix","map":["FL","SR"]}]})
    left,right=35,50
    start,end=TICK(left),TICK(right)
    expected=[(initial+8008+i-37,0 if ch==0 else 5,v) for i,ch,v in marks]
    # The fixture's picture end is later than the sound interval, so the
    # complete 50-frame PCM print has a stable known extent.
    full=d/"linked-full.wav"
    crop=d/"linked-crop.wav"
    full_meta=c("export_surround_master",path=str(full),delivery={"mode":"analyze"})
    assert full_meta["sample_frames"]==end
    assert decode(full)==marker_pcm(end,6,expected)
    crop_meta=c("export_surround_master",path=str(crop),start_frame=left,end_frame=right,
                delivery={"mode":"analyze"})
    cropped=decode(crop)
    assert cropped==marker_pcm(end-start,6,[(i-start,ch,v) for i,ch,v in expected])
    close(crop_meta["delivery"]["measurements"]["sample_peak_dbfs_per_channel"][0],
          20*math.log10(1234567/BASE),1e-10)
    close(crop_meta["delivery"]["measurements"]["sample_peak_dbfs_per_channel"][5],
          20*math.log10(765432/BASE),1e-10)
    print(json.dumps({"frames":N,"analysis_lufs":m["integrated_lufs"],"ffmpeg_lufs":fi,
                      "normalized_lufs":measured["integrated_lufs"],"ffmpeg_normalized_lufs":fi2,
                      "normalized_true_peak_dbtp":measured["true_peak_dbtp"],
                      "ffmpeg_normalized_peak":fp2,"tail_sample_peak_dbfs":result["sample_peak_dbfs"],
                      "tail_true_peak_dbtp":result["true_peak_dbtp"],"strict_rejection_preserves_old_master":True}))

if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-surround-delivery-") as tmp,Kimo(str(exe),timeout=240) as k:proof(k,Path(tmp))

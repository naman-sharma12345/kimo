"""Authored surround is separate; actual legacy audio delivery declares graph omission."""
import array,json,os,subprocess,tempfile
from pathlib import Path
from surround_master_stdio import Kimo,source
BASE=1<<23
def peak(path):
    pcm=subprocess.check_output(["ffmpeg","-v","error","-i",str(path),"-map","0:a:0","-c:a","pcm_f32le","-f","f32le","-"])
    a=array.array("f");a.frombytes(pcm)
    if os.sys.byteorder!="little":a.byteswap()
    return max(map(abs,a),default=0.)
def loss(reply,mode="legacy_stereo"):
    assert reply["audio_mix"]==mode,reply
    assert any(x["kind"]=="authored_surround_mix" and x["omitted"] for x in reply["audio_losses"]),reply
def no_loss(reply):
    assert "audio_mix" not in reply and "audio_losses" not in reply,reply
def proof(k,d):
    c=k.call;c("new_project",width=64,height=64,fps=25)
    t=c("add_track")["track_id"]
    c("add_clip",track_id=t,source_type="solid",start=0,duration=.4,color=[.125,.125,.125,1])
    wav=d/"stereo.wav";source(wav,2,[(i,j,BASE//4) for i in range(48000) for j in range(2)])
    a=c("import_media",path=str(wav))["asset_id"]
    t=c("add_audio_clip",asset_id=a,start=0,duration=.4)["track_id"]
    c("set_surround_mix",graph={"routes":[{"track_id":t,"source":"stereo_mix"}],"master":{"mute":True}})
    # Native graph is real silence; legacy stereo is still intentionally
    # independent. Do not change either signal, disclose selected audio path.
    native=d/"native-muted.wav";n=c("export_surround_master",path=str(native));no_loss(n)
    assert n["authored_graph"] and peak(native)==0.
    native2=d/"native-alias.wav";n=c("export_audio_as",path=str(native2),channels=6);no_loss(n)
    assert n["authored_graph"] and peak(native2)==0.
    movie=d/"movie.mp4";m=c("export",path=str(movie));loss(m)
    stereo=d/"legacy.wav";s=c("export_audio",path=str(stereo));loss(s)
    stereo24=d/"legacy24.wav";s24=c("export_audio_as",path=str(stereo24),channels=2);loss(s24)
    assert peak(movie)>0.1 and peak(stereo)>0.1 and peak(stereo24)>0.1
    # Picture only has no legacy audio selection and remains unlabelled.
    pic=d/"picture.mp4";p=c("export",path=str(pic),audio=False);no_loss(p)
    streams=json.loads(subprocess.check_output(["ffprobe","-v","error","-show_streams","-of","json",str(pic)]))["streams"]
    assert [s["codec_type"] for s in streams]==["video"]
    joined=d/"joined.mp4";j=c("join_export",parts=[str(pic)],path=str(joined));loss(j);assert peak(joined)>0.1
    # The job snapshots graph omission when it starts, not whatever the
    # live project contains at a later status call.
    jobpath=d/"job.mp4"
    job=c("export_job_start",path=str(jobpath),fast=False,wait=True,chunk_s=.4)
    assert job["status"]["state"]=="done",job
    loss(job["status"]);loss(job["status"]["result"])
    assert peak(jobpath)>0.1
    c("set_surround_mix",graph=None)
    status=c("job_status",job_id=job["job_id"]);loss(status);loss(status["result"])
    plain=d/"plain.wav";no_loss(c("export_audio",path=str(plain)))
    assert abs(peak(plain)-peak(stereo))<1e-7
    print(json.dumps({"authored_native_peak":peak(native),"legacy_movie_peak":peak(movie),
                      "legacy_pcm16_peak":peak(stereo),"legacy_pcm24_peak":peak(stereo24),
                      "legacy_disclosure":True,"picture_only_unchanged":True,"native_alias_unchanged":True,
                      "job_snapshot_disclosure_after_graph_clear":True,"graph_free_response_unchanged":True}))
if __name__=="__main__":
    root=Path(__file__).resolve().parents[1]
    exe=Path(os.environ.get("KIMO_BIN",str(root/"target"/"release"/("kimo-mcp.exe" if os.name=="nt" else "kimo-mcp")))).resolve()
    with tempfile.TemporaryDirectory(prefix="kimo-legacy-audio-notice-") as t,Kimo(str(exe),timeout=240) as k:proof(k,Path(t))

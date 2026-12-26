#!/usr/bin/env python3
"""Public stdio MCP proof with a known, original translated texture.
No stock or artistic claim: exact fixture motion makes residual/anchor
accuracy measurable. Native Kimo performs tracking, fitting, key baking,
rendering, and undo. ffmpeg only encodes the original fixture and reads
back one tiny still. Usage: python this.py --repo CHECKOUT --mcp BINARY --out DIR
"""
import argparse,copy,hashlib,json,os,subprocess,sys
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument("--repo",required=True,type=Path);p.add_argument("--mcp",required=True,type=Path)
p.add_argument("--out",required=True,type=Path);a=p.parse_args()
sys.path.insert(0,str(a.repo.resolve()/"examples"))
from mcp_client import Kimo,KimoError
os.environ["KIMO_SPECTATOR"]="off";os.environ["KIMO_AUTO_PROXY"]="off"
out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
W,H,FPS=192,128,24
# Deterministic nonperiodic, mildly blurred texture, moved exactly 2px x
# and 1px y per source frame; no AI-rendered footage or compositing.
seed=1234567;mask=(1<<64)-1
noise=[]
for i in range(W*H):
    seed=(seed^(seed<<13))&mask;seed^=seed>>7;seed=(seed^(seed<<17))&mask;noise.append(seed&255)
texture=bytearray(W*H)
for y in range(1,H-1):
    for x in range(1,W-1):
        v=sum(noise[yy*W+xx] for yy in range(y-1,y+2) for xx in range(x-1,x+2))//9
        texture[y*W+x]=max(0,min(255,v*3-256))
plate=out/"translation.mkv"
frames=bytearray()
for k in range(12):
    f=bytearray([20])*(W*H)
    for y in range(k,H):
        f[y*W+2*k:(y+1)*W]=texture[(y-k)*W:(y-k)*W+W-2*k]
    frames.extend(f)
subprocess.run(["ffmpeg","-v","error","-y","-f","rawvideo","-pix_fmt","gray","-s","192x128","-r","24","-i","pipe:0","-an","-c:v","ffv1","-threads","1",str(plate)],input=frames,check=True)
record={"fixture":"original procedural measurement texture, known (+2,+1) px per native source frame; FFV1 lossless, no audio",
        "fixture_sha256":hashlib.sha256(plate.read_bytes()).hexdigest(),"mcp_sha256":hashlib.file_digest(a.mcp.open("rb"),"sha256").hexdigest()}
with Kimo(str(a.mcp.resolve()),timeout=120) as k:
    record["server"]=k.server_info
    record["search"]=[]
    for q in ("apply_track_fit","bake stored homography fit into editable corner pin keys","apply robust tracking fit to a graphic"):
        for g in (None,"tracking"):
            req={"query":q,"limit":8}
            if g:req["group"]=g
            hits=k.call("search_tools",**req)["matches"]
            record["search"].append({"query":q,"group":g,"names":[x["name"] for x in hits],
                "apply_track_fit_rank":next((i+1 for i,x in enumerate(hits) if x["name"]=="apply_track_fit"),None)})
    d=k.call("kimo_describe",action="apply_track_fit");assert d["group"]=="tracking" and d["mutates"]
    record["registry"]=d
    def call(tool,**kw):return k.call(tool,observe="off",**kw)
    call("project_set",width=W,height=H,fps=FPS)
    tr=call("add_track")["track_id"];ast=call("import_media",path=str(plate))["asset_id"]
    src=call("add_clip",track_id=tr,source_type="media",asset_id=ast,start=2,in_point=1/24,duration=10/24,fit="stretch")["clip_id"]
    roi=[.20,.22,.67,.22,.67,.70,.20,.70]
    track=call("track_features",clip_id=src,roi=roi,start=2,end=7,max_features=120,min_distance=5,window=6,levels=2,fb_threshold_px=.5)
    assert track["source_binding"]["status"]=="bound";record["track"]=track
    fit=call("fit_track_homography",track_id=track["track_id"],corners=roi,smooth=0,ransac_threshold_px=1,include_rows=False)
    record["fit_summary"]=fit["summary"]
    tr=call("add_track")["track_id"];dst=call("add_clip",track_id=tr,source_type="solid",color=[1,0,0],start=51/24,duration=4/24)["clip_id"]
    bef=k.call("get_project");hist=k.call("history_list")
    args=dict(fit_id=fit["fit_id"],target_clip_id=dst,include_rows=True,max_heldout_p95_px=2)
    plan=k.group_call("tracking","apply_track_fit",**args);record["plan"]=plan
    assert plan["ready"] and plan["timeline_frame_range"]==[51,55] and plan["fit_relative_frame_range"]==[1,5],plan
    assert bef==k.call("get_project") and hist==k.call("history_list")
    def fail(**kw):
        try:k.call("apply_track_fit",**kw)
        except KimoError as e:msg=e.text.splitlines()[0]
        else:raise AssertionError("unexpected success")
        assert bef==k.call("get_project") and hist==k.call("history_list")
        return msg
    rejects=[fail(**args,dry_run=False),fail(**args,dry_run=False,expect_revision="stale")]
    bad=k.call("apply_track_fit",**dict(args,min_heldout=1000))
    assert not bad["ready"] and bad["failed_frames"]==4
    rejects.append(fail(**dict(args,min_heldout=1000),dry_run=False,expect_revision=bad["revision"]))
    result=k.group_call("tracking","apply_track_fit",**args,dry_run=False,expect_revision=plan["revision"])
    assert result["applied"] and result["keys_written"]==32;record["bake"]=result
    curve=k.call("get_curve",clip_id=dst,property="pin0x")["keys"];assert len(curve)==4
    errors=[]
    for i,row in enumerate(plan["rows"]):
        q=row["quad_px"];errors.append(max(abs(q[0]-.2*W-2*(i+1)),abs(q[1]-.22*H-(i+1))))
        assert abs(curve[i]["time"]-i/24)<1e-8 and abs(curve[i]["value"]-q[0])<1e-8
    assert max(errors)<1.5;record["max_measured_anchor_error_px"]=max(errors);record["editable_pin0x"]=curve
    img=out/"native-pinned-insert.png";k.call("render_frame",time=53/24,path=str(img))
    rgb=subprocess.check_output(["ffmpeg","-v","error","-i",str(img),"-f","rawvideo","-pix_fmt","rgb24","-"])
    q=plan["rows"][2]["quad_px"];x=int((q[0]+q[4])/2);y=int((q[1]+q[5])/2);pixel=list(rgb[(y*W+x)*3:(y*W+x)*3+3])
    assert pixel[0]>200 and pixel[1]<50 and pixel[2]<50,pixel
    record["rendered_insert_pixel_rgb8"]=pixel;record["still_sha256"]=hashlib.sha256(img.read_bytes()).hexdigest()
    call("undo");assert bef==k.call("get_project");record["one_undo_exact"]=True
    # Leave source bytes changed, but no decoding occurs: the source digest
    # must reject the old track even if path/size/mtime are unchanged.
    st=plate.stat();old=plate.read_bytes();bad=bytearray(old);bad[-1]^=1
    plate.write_bytes(bad);os.utime(plate,ns=(st.st_atime_ns,st.st_mtime_ns))
    try:k.call("apply_track_fit",**args)
    except KimoError as e:record["same_mtime_source_drift"]=e.text.splitlines()[0]
    else:raise AssertionError("stale media accepted")
    assert bef==k.call("get_project")
    plate.write_bytes(old);os.utime(plate,ns=(st.st_atime_ns,st.st_mtime_ns))
    record["atomic_rejections"]=rejects
record["pass"]=True
(out/"native-receipt.json").write_text(json.dumps(record,indent=2))
print(json.dumps({"server":record["server"],"search":record["search"],"anchor_error_px":record["max_measured_anchor_error_px"],
 "pixel":record["rendered_insert_pixel_rgb8"],"keys":record["bake"]["keys_written"],"exact_undo":record["one_undo_exact"],"pass":True},indent=2))

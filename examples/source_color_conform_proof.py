"""Native original-media metadata conform proof. Real tagged FFV1/HEVC samples,
not camera RAW footage or inferred calibration.
Usage: python examples/source_color_conform_proof.py binary new_output
Requires Python stdlib, FFmpeg/ffprobe, existing MCP client.
"""
import argparse,hashlib,json,math,os,struct,subprocess
from pathlib import Path
from mcp_client import Kimo
from hlg_reference_delivery_proof import W,H,FPS,T,raw,stream,display_nits,pq_code,reject
PATCHES=[(0.,0.,0.),(.1,.1,.1),(.5,.5,.5),(.75,.75,.75),
         (.64,.4,.3),(.75,.7,.3),(1.,1.,1.),(.3,.8,.5)]
def frame(patches):
    row=b"".join(struct.pack("<HHHH",*(round(v*65535) for v in rgb),65535)*8 for rgb in patches)
    return row*H
def source(path,primaries,transfer,codec="ffv1"):
    px=frame(PATCHES)
    if codec=="ffv1":
        pix,mat,ran,tag,scale="gbrp16le","gbr","full","pc",""
        encode=["-c:v","ffv1"]
    else:
        pix={"hevc":"yuv420p10le","h264":"yuv420p","prores":"yuv422p10le"}[codec]
        mat,ran,tag,scale="bt709","limited","tv","scale=in_range=pc:out_color_matrix=bt709:out_range=tv,"
        encode={"hevc":["-c:v","libx265","-crf","0","-x265-params","pools=1:frame-threads=1:log-level=error","-tag:v","hvc1"],
                "h264":["-c:v","libx264","-qp","0","-preset","ultrafast","-threads","1"],
                "prores":["-c:v","prores_ks","-profile:v","3","-threads","1","-bsf:v","prores_metadata=color_primaries=bt709:color_trc=bt709:colorspace=bt709","-movflags","+write_colr"]}[codec]
    subprocess.run(["ffmpeg","-v","error","-y","-filter_threads","1","-threads","1","-f","rawvideo","-pix_fmt","rgba64le","-s",f"{W}x{H}","-r",str(FPS),"-i","-","-frames:v","2",
       "-vf",f"{scale}format={pix},setparams=range={ran}:color_primaries={primaries}:color_trc={transfer}:colorspace={mat}",
       "-color_primaries",primaries,"-color_trc",transfer,"-colorspace",mat if codec!="ffv1" else "rgb","-color_range",tag,
       "-pix_fmt",pix,*encode,"-threads","1","-metadata","comment=Kimo-A",str(path)],input=px*2,check=True)
    s=stream(path)
    assert (s["color_primaries"],s["color_transfer"],s["color_space"],s["nb_read_frames"])==(primaries,transfer,mat,"2"),s
    # MOV nclc has no range flag: ProRes may retain all other tags while
    # ffprobe reports no range. Never guess TV range merely from the codec.
    allowed=(tag,None,"unknown","unspecified") if codec=="prores" else (tag,)
    assert s.get("color_range") in allowed,s
    return s
def srgb(v):return 12.92*v if v<=.0031308 else 1.055*v**(1/2.4)-.055
def bt709(v):return v/4.5 if v<.081 else ((v+.099)/1.099)**(1/.45)
def srgb_inv(v):return v/12.92 if v<=.04045 else ((v+.055)/1.055)**2.4
def mv(m,v):return [sum(x*y for x,y in zip(row,v)) for row in m]
def inv(m):
    # Independent Gauss-Jordan inverse for primary xy matrix, no copied Kimo coefficients.
    a=[list(row)+[float(i==j) for j in range(3)] for i,row in enumerate(m)]
    for k in range(3):
        pivot=max(range(k,3),key=lambda i:abs(a[i][k]));a[k],a[pivot]=a[pivot],a[k]
        factor=a[k][k];a[k]=[x/factor for x in a[k]]
        for i in range(3):
            if i!=k:
                f=a[i][k];a[i]=[x-f*y for x,y in zip(a[i],a[k])]
    return [row[3:] for row in a]
def xyz_matrix(primaries):
    cols=[[x/y,1.,(1-x-y)/y] for x,y in primaries]
    matrix=list(map(list,zip(*cols)))
    x,y=.3127,.3290
    scale=mv(inv(matrix),[x/y,1.,(1-x-y)/y])
    return [[v*scale[j] for j,v in enumerate(row)] for row in matrix]
P3_TO_XYZ=xyz_matrix([(.68,.32),(.265,.69),(.15,.06)])
XYZ_TO_709=inv(xyz_matrix([(.64,.33),(.30,.60),(.15,.06)]))
def p3_to_srgb(a):return [min(1.,max(0.,srgb(v))) for v in mv(XYZ_TO_709,mv(P3_TO_XYZ,[srgb_inv(v) for v in a]))]

def rgb16_error(src,dst,transform):
    assert len(src)==len(dst)==W*H*8
    err=max(abs(b[i]-65535*v) for a,b in zip(struct.iter_unpack("<HHHH",src),struct.iter_unpack("<HHHH",dst)) for i,v in enumerate(transform([n/65535 for n in a[:3]])))
    assert err<=2.,err
    return err
def add(k,track,path,start):
    a=k.call("import_media",path=str(path))["asset_id"]
    return k.call("add_clip",track_id=track,source_type="media",asset_id=a,start=start,duration=T)["clip_id"]
def save(k,path):k.call("save_project",path=str(path));return json.loads(path.read_text())
def plan(k,ids,**extra):return k.call("conform_input_color",clip_ids=ids,**extra)
def apply(k,ids,p,**extra):
    return k.call("conform_input_color",clip_ids=ids,dry_run=False,expect_revision=p["revision"],expect_plan=p["plan"],**extra)
def project_props(k,ids):
    by={c["id"]:c for t in k.call("get_project")["tracks"] for c in t["clips"]}
    return {cid:tuple(by[cid]["props"].get(x,{}).get("base") for x in ["input_gamut","input_transfer"]) for cid in ids}
def original_asset(k,cid):
    return next(c["source"]["asset"] for t in k.call("get_project")["tracks"] for c in t["clips"] if c["id"]==cid)
def main():
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("output",type=Path);a=a.parse_args()
    o=a.output.resolve();o.mkdir(parents=True,exist_ok=False)
    video=o/"rec709.mkv";source(video,"bt709","bt709")
    limited=o/"rec709-hevc.mp4";source(limited,"bt709","bt709","hevc")
    p3=o/"p3-srgb.mkv";source(p3,"smpte432","iec61966-2-1")
    h264=o/"rec709-h264.mp4";source(h264,"bt709","bt709","h264")
    prores=o/"rec709-prores.mov";prores_header=source(prores,"bt709","bt709","prores")
    prores_tagged=prores_header.get("color_range")=="tv"
    linear=o/"linear-rec709.mkv";source(linear,"bt709","linear")
    bad=o/"conflict.mkv";source(bad,"bt709","arib-std-b67")
    hlg=o/"hlg.mkv";source(hlg,"bt2020","arib-std-b67")
    pq=o/"pq.mkv";source(pq,"bt2020","smpte2084")
    settings=dict(enabled=True,linear_resample=True,working_gamut=0,input_gamut=0,input_transfer=1,output_gamut=0,output_transfer=1,reference_white=100)
    res={"scope":"actual source-coded native fixture, not camera RAW","source_stream":stream(video),"limited_stream":stream(limited),"p3_stream":stream(p3),"h264_stream":stream(h264),"prores_stream":stream(prores),"linear_stream":stream(linear),"hlg_stream":stream(hlg),"pq_stream":stream(pq)}
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS)
        track=k.call("add_track")["track_id"]
        c0=add(k,track,video,0);c1=add(k,track,video,T);c2=add(k,track,limited,2*T);c3=add(k,track,p3,3*T);c4=add(k,track,h264,4*T);c5=add(k,track,prores,5*T);c6=add(k,track,linear,6*T);invalid=add(k,track,bad,7*T)
        pairs=[(c0,(0,8)),(c1,(0,8)),(c2,(0,8)),(c3,(2,1)),(c4,(0,8)),(c6,(0,0))]
        if prores_tagged:pairs.insert(5,(c5,(0,8)))
        ids=[cid for cid,_ in pairs]
        expected=dict(pairs)
        unchanged={cid:(None,None) for cid in ids}
        # Default unmanaged project can inspect but cannot silently enable a color pipeline.
        da=plan(k,[c0])
        assert da["ready"] is False and da["rows"][0]["proposed"]["transfer"]==8
        assert project_props(k,[c0])[c0]==(None,None)
        k.call("set_color_pipeline",settings=settings)
        # Import legitimate video first; then replace that fixture with a
        # local ffconcat playlist pointing at a valid sibling source. The
        # strict conform must not let ffprobe autodetect/follow it.
        original_h264=h264.read_bytes();h264_stat=h264.stat()
        h264.write_text("ffconcat version 1.0\nfile rec709.mkv\n")
        try:
            disguised=plan(k,[c4])
            assert not disguised["ready"] and "strict local video header probe failed" in disguised["rows"][0]["reason"],disguised
            reject(k,"conform_input_color",clip_ids=[c4],dry_run=False,expect_revision=disguised["revision"],expect_plan=disguised["plan"])
            assert project_props(k,[c4])[c4]==(None,None)
        finally:
            h264.write_bytes(original_h264);os.utime(h264,ns=(h264_stat.st_atime_ns,h264_stat.st_mtime_ns))
        res["disguised_playlist_rejected_before_autodetect"]=True
        k.call("render_high_bit_still",time=0,path=str(o/"before.png"))
        if not prores_tagged:
            q=plan(k,[c5]);assert not q["ready"] and "range" in q["rows"][0]["reason"],q
            reject(k,"conform_input_color",clip_ids=[c5],dry_run=False,expect_revision=q["revision"],expect_plan=q["plan"])
            assert project_props(k,[c5])[c5]==(None,None)
            res["ProRes_range_absent_blocked"]=True
        # Honor existing exact-media pins (no repinning by the color tool).
        aid=original_asset(k,c0)
        k.call("pin_original_media",asset_ids=[aid])
        history=k.call("history_list")
        p=plan(k,ids)
        assert p["ready"] and p["unique_sources_inspected"]==len(ids)-1,p
        assert p["rows"][0]["existing_original_pin_verified"] is True
        assert [(r["proposed"]["gamut"],r["proposed"]["transfer"]) for r in p["rows"]]==[g for _,g in pairs]
        assert project_props(k,ids)==unchanged and k.call("history_list")==history
        # A byte change must invalidate even a pinned original with unchanged tags/stat.
        # Exact file byte identity, not just header/size/mtime. Edit a non-color Matroska comment.
        original=video.read_bytes();st=video.stat();assert b"Kimo-A" in original
        changed=original.replace(b"Kimo-A",b"Kimo-B",1);assert len(changed)==len(original) and changed!=original
        video.write_bytes(changed);os.utime(video,ns=(st.st_atime_ns,st.st_mtime_ns))
        try:
            invalid_pin=plan(k,[c0])
            assert not invalid_pin["ready"] and "content identity mismatch" in invalid_pin["rows"][0]["reason"],invalid_pin
            stale=reject(k,"conform_input_color",clip_ids=ids,dry_run=False,expect_revision=p["revision"],expect_plan=p["plan"])
            assert "source_or_plan_drift" in stale,stale
            assert project_props(k,ids)==unchanged and k.call("history_list")==history
        finally:video.write_bytes(original);os.utime(video,ns=(st.st_atime_ns,st.st_mtime_ns))
        p=plan(k,ids);assert p["ready"]
        bad_plan=plan(k,[c0,invalid]);assert bad_plan["ready"] is False
        reject(k,"conform_input_color",clip_ids=[c0,invalid],dry_run=False,expect_revision=bad_plan["revision"],expect_plan=bad_plan["plan"])
        assert project_props(k,ids)==unchanged and k.call("history_list")==history
        committed=apply(k,ids,p);assert committed["committed"] and committed["change_count"]==len(ids)
        assert project_props(k,ids)==expected and k.call("history_list")["next_undo"]=="conform declared source color"
        result_history=k.call("history_list")
        assert len(result_history["undo"])==len(history["undo"])+1
        again=plan(k,ids);assert again["ready"] and again["change_count"]==0
        assert not apply(k,ids,again)["committed"] and k.call("history_list")==result_history
        k.call("undo");assert project_props(k,ids)==unchanged
        k.call("redo");assert project_props(k,ids)==expected
        save(k,o/"conformed.kimo")
        k.call("render_high_bit_still",time=0,path=str(o/"conformed.png"))
        res["BT709_RGB16_to_sRGB16_max_code_error"]=rgb16_error(raw(video,limit=1),raw(o/"conformed.png"),lambda a:[srgb(bt709(v)) for v in a])
        assert raw(o/"before.png")!=raw(o/"conformed.png")
        k.call("render_high_bit_still",time=2*T,path=str(o/"limited-conformed.png"))
        res["BT709_YUV10_to_sRGB16_max_code_error"]=rgb16_error(raw(limited,limit=1),raw(o/"limited-conformed.png"),lambda a:[srgb(bt709(v)) for v in a])
        samples=[
            ("P3D65_RGB16",p3,3*T,p3_to_srgb),
            ("H264_YUV8",h264,4*T,lambda a:[srgb(bt709(v)) for v in a]),
            ("linear_RGB16",linear,6*T,lambda a:[srgb(v) for v in a]),
        ]
        if prores_tagged:samples.append(("ProRes_YUV10",prores,5*T,lambda a:[srgb(bt709(v)) for v in a]))
        for name,asset,start,transform in samples:
            k.call("render_high_bit_still",time=start,path=str(o/f"{name}-conformed.png"))
            res[name+"_to_Rec709_sRGB16_max_code_error"]=rgb16_error(raw(asset,limit=1),raw(o/f"{name}-conformed.png"),transform)
        res["stale_source_bytes_same_size_mtime_rejected"]=True;res["mixed_invalid_batch_rejected_no_partial"]=True
        res["existing_original_pin_mismatch_blocked"]=True
        res["dry_run_and_noop_preserve_history_single_commit_undo_redo"]=True
        # Authored static override is never overwritten silently.
        k.call("set_clip_input_color",clip_id=c0,gamut=0,transfer=1)
        p=plan(k,[c0]);assert not p["ready"] and "authored" in p["rows"][0]["reason"]
        p=plan(k,[c0],replace_existing=True);assert p["ready"]
        assert apply(k,[c0],p,replace_existing=True)["committed"]
    with Kimo(str(a.binary.resolve())) as k:
        k.call("project_set",width=W,height=H,fps=FPS)
        track=k.call("add_track")["track_id"]
        h=add(k,track,hlg,0);p=add(k,track,pq,T)
        hdr=dict(enabled=True,linear_resample=True,working_gamut=1,input_gamut=1,input_transfer=0,output_gamut=1,output_transfer=6,reference_white=203)
        k.call("set_color_pipeline",settings=hdr)
        assert plan(k,[h],reference_white_nits=203)["ready"] is False
        k.call("set_color_pipeline",settings=dict(hdr,hlg_input_reference_peak_nits=1000))
        assert plan(k,[h,p])["ready"] is False
        approved=plan(k,[h,p],reference_white_nits=203)
        assert approved["ready"] and [r["proposed"]["transfer"] for r in approved["rows"]]==[7,6]
        assert apply(k,[h,p],approved,reference_white_nits=203)["committed"]
        k.call("render_high_bit_still",time=0,path=str(o/"conformed-hlg-to-pq.png"))
        res["HLG16_to_PQ16_max_code_error"]=rgb16_error(raw(hlg,limit=1),raw(o/"conformed-hlg-to-pq.png"),lambda a:[pq_code(v) for v in display_nits(a)])
        k.call("render_high_bit_still",time=T,path=str(o/"conformed-pq.png"))
        res["PQ16_same_reference_max_code_error"]=rgb16_error(raw(pq,limit=1),raw(o/"conformed-pq.png"),lambda a:a)
        res["HDR_white_and_HLG_peak_require_explicit_existing_declaration"]=True
    (o/"verified.json").write_text(json.dumps(res,indent=2));print(json.dumps(res,indent=2))
if __name__=="__main__":main()

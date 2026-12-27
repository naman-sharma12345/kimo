#!/usr/bin/env python3
"""Actual native sealed multi-plane shot acquisition and editable joint roto.

Two CC0 native RGB16 stock textures with independently authored plane motions.
Compare single legacy native tracking to one shared immutable FFV1 stream:
full registered picture digests, every raw feature coordinate/role/status,
per-frame loss and heldout geometry, exact native measured fits and EXRs.
Run all four Boolean mattes and a real-stock grade. No claim of captured
natural geometry or bit-verified retroactive legacy measurement provenance.
"""
import argparse,copy,hashlib,json,os,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from PIL import Image,ImageDraw,ImageFont
from multi_plane_roto_stock_proof import (W,H,FPS,STRICT,GAIN,prepare,track,roi,request,render,
    independent,ellipse_points,display,sha,ffmpeg)
from multi_backing_stock_proof import PROVENANCE
ROLES=("screen","occluder")


def digest(a):return hashlib.sha256(a.tobytes()).hexdigest()
def batch_request(clip,path,masks):
    return {"clip_id":clip,"expect_source_sha256":sha(path),"start":0,"end":3,"planes":[{"id":name,"roi":roi(name),"masks":masks[name],"max_features":240,"min_distance":4.,"window":5,"levels":2,"fb_threshold_px":.12,"holdout_every":4,"min_train":12,"min_heldout":6,"min_train_hull_fraction":.05,"min_heldout_hull_fraction":.03,"max_heldout_p95_px":STRICT} for name in ROLES]}


def panel(out,sources,matte,grade,features,stats):
    im=Image.new("RGB",(1032,516),(14,22,31));d=ImageDraw.Draw(im);title=ImageFont.load_default(size=22);text=ImageFont.load_default(size=14);sub=ImageFont.load_default(size=16)
    d.text((16,10),"KIMO / Sealed single-pass multi-plane shot acquisition",font=title,fill="#edf5fa")
    d.text((16,40),"Actual CC0 stock textures; authored independent motion. One verified original stream; separate visible features.",font=text,fill="#b7ccdc")
    for j,i in enumerate((0,3)):
        y=87+211*j
        for col,name,img in [(0,f"Native measured features / frame {i}",sources[i]),(1,f"Sealed-fit joint matte / frame {i}",matte[i]),(2,f"Native managed grade / frame {i}",grade[i])]:
            x=16+col*336;d.text((x,y-22),name,font=sub,fill="#e2eef4");p=display(img) if col!=1 else Image.fromarray(np.uint8(np.rint(np.clip(img[:,:,:3],0,1)*255)))
            if col==0:
                pd=ImageDraw.Draw(p)
                for role,color in [("screen","#43d7ed"),("occluder","#ffcf67")]:
                    for f in features[role]["feature_data"]:
                        z=f["positions"][i]
                        if z["alive"]:
                            x0,y0=z["xy"];r=2 if f["role"]=="held_out" else 1;pd.ellipse((x0-r,y0-r,x0+r,y0+r),outline=color,width=1)
            im.paste(p,(x,y))
    d.text((16,494),f"1 stream / 2 planes | {stats['feature_position_records']:,} exact feature records | {stats['hard_rgba_words_exact']:,} exact hard-matte words | Outside exact >= {min(stats['outside_unchanged_pixels']):,} px/frame",font=text,fill="#a3e4d6")
    im.save(out/"comparison.png")


def run(binary,stock,out):
    path,masks=prepare(stock,out);sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"));from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";refusals={};features={};legacy_features={};sealed_fits={};plans={};stats={"feature_position_records":0,"hard_rgba_words_exact":0,"hard_max_area_error":0.,"known_motion_max_area_error":0.,"outside_unchanged_pixels":[]}
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;clip,asset,tracks,fits,known=track(c,path,masks);original=c("get_project");batch=batch_request(clip,path,masks)
        def reject(label,needle,tool,**args):
            before=c("get_project");prior=c("track_set_info")
            try:c(tool,**args)
            except KimoError as e:assert needle in str(e),(label,str(e));assert before==c("get_project") and prior==c("track_set_info"),label;refusals[label]=str(e)
            else:raise AssertionError(label)
        bad=copy.deepcopy(batch);bad["planes"][1]["masks"][3]["visibility"]["sha256"]="0"*64;reject("late_mask_bad_hash","reviewed SHA256","track_features_masked_set",**bad)
        bad=copy.deepcopy(batch);bad["planes"][1]["id"]="screen";reject("duplicate_plane","distinct","track_features_masked_set",**bad)
        bad=copy.deepcopy(batch);bad["planes"][1]["roi"]=bad["planes"][0]["roi"];reject("duplicate_roi","distinct reference ROIs","track_features_masked_set",**bad)
        bad=copy.deepcopy(batch);bad["planes"][1]["start"]=0;reject("plane_clock_override","override common source or clock","track_features_masked_set",**bad)
        bad=copy.deepcopy(batch);bad["expect_source_sha256"]="0"*64;reject("wrong_reviewed_original","snapshot SHA256","track_features_masked_set",**bad)
        source_bytes=path.read_bytes();st=path.stat();decoy=bytearray(source_bytes);decoy[-1]^=1;path.write_bytes(decoy);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns));assert path.stat().st_size==st.st_size and path.stat().st_mtime_ns==st.st_mtime_ns
        try:reject("same_stat_live_change","snapshot SHA256","track_features_masked_set",**batch)
        finally:path.write_bytes(source_bytes);os.utime(path,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert sha(path)==batch["expect_source_sha256"]
        before_count=len(c("track_set_info")["track_sets"]);sealed=c("track_features_masked_set",**batch)
        assert sealed["published"] and sealed["plane_count"]==2 and sealed["native_decode_launches"]==1 and sealed["source_read_profile"]=="immutable_ffv1_sha256_shared_v1" and len(c("track_set_info")["track_sets"])==before_count+2 and c("get_project")==original
        # Independent raw original FFmpeg RGBA16 oracle; explicit managed
        # identity input/no resize profile means exactly one float division.
        raw=ffmpeg(["-threads","1","-i",path,"-f","rawvideo","-pix_fmt","rgba64le","pipe:1"])
        words=np.frombuffer(raw,dtype="<u2").reshape(4,H,W,4);floats=words.astype(np.float32)/np.float32(65535);q=np.uint8(np.floor(np.clip(floats,0,1)*np.float32(255)+np.float32(.5)))
        for i,r in enumerate(sealed["decoded_frames"]):assert r=={"frame":i,"rgba_f32le_sha256":digest(floats[i].astype("<f4")),"rgba8_sha256":digest(q[i])},r
        stats["decoded_rgba_f32_words_exact"]=int(floats.size);stats["decoded_rgba8_bytes_exact"]=int(q.size)
        for j,name in enumerate(ROLES):
            old=c("track_set_info",track_id=tracks[name]["track_id"],frames=[0,1,2,3],include_status=True);new=c("track_set_info",track_id=sealed["planes"][j]["track_id"],frames=[0,1,2,3],include_status=True);legacy_features[name]=old;features[name]=new
            assert old["feature_data"]==new["feature_data"] and old["source_binding"]==new["source_binding"] and "measurement_source" not in old["visibility"]
            e=new["visibility"]["measurement_source"];assert e["batch_id"]==sealed["batch_id"] and e["plane_id"]==name and e["source_sha256"]==sha(path) and e["acquisition_sha256"]==sealed["acquisition_sha256"]
            assert old["visibility"]["rows"]==new["visibility"]["rows"] and old["visibility"]["permanent_losses"]==new["visibility"]["permanent_losses"]
            stats["feature_position_records"]+=sum(len(f["positions"]) for f in new["feature_data"])
            fit=c("fit_track_homography",track_id=new["track_id"],corners=roi(name),smooth=0,f_scale_px=.05,ransac_threshold_px=.10,min_train=12,max_nfev=150);info=c("fit_info",fit_id=fit["fit_id"],frames=[0,1,2,3]);assert info["frames_data"]==fits[name]["info"]["frames_data"] and fit["summary"]["fit_worst_frame_p95_px"]==fits[name]["fit"]["summary"]["fit_worst_frame_p95_px"]<=STRICT;sealed_fits[name]={"fit":fit,"info":info}
        old_req=request(clip,path,fits);old_req["require_sealed_measurement"]=True;reject("legacy_not_upgraded","legacy tracks cannot be upgraded","apply_track_fit_roto_set",**old_req)
        new_req=request(clip,path,sealed_fits);new_req["require_sealed_measurement"]=True;bad=copy.deepcopy(new_req);bad["planes"][1]["id"]="wrong-role";reject("role_mismatch","sealed role/source/profile mismatch","apply_track_fit_roto_set",**bad)
        other=c("track_features_masked_set",**batch);other_fit=c("fit_track_homography",track_id=other["planes"][1]["track_id"],corners=roi("occluder"),smooth=0,f_scale_px=.05,ransac_threshold_px=.10,min_train=12,max_nfev=150);bad=copy.deepcopy(new_req);bad["planes"][1]["fit_id"]=other_fit["fit_id"];reject("different_acquisition","one common acquisition batch","apply_track_fit_roto_set",**bad)
        sources=render(c,out/"source-native");assert np.array_equal(sources.view(np.uint32),floats.view(np.uint32))
        def attach(req,verified=False):
            plan=c("apply_track_fit_roto_set",**req);assert plan["ready"]
            if verified:assert plan["measurement_source"]["batch_id"]==sealed["batch_id"] and plan["measurement_source"]["authoring_receipt_only"]
            args=dict(req,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"])
            if verified and "drop_review_mode" not in refusals:reject("drop_review_mode","plan_drift","apply_track_fit_roto_set",**dict(args,require_sealed_measurement=False))
            return plan,c("apply_track_fit_roto_set",**args)["effect_id"]
        for op in ("union","intersect","xor","subtract"):
            exp={"op":op,"args":list(ROLES)};req=request(clip,path,fits,exp);plan,effect=attach(req);reference=render(c,out/f"legacy-{op}");c("remove_effect",clip_id=clip,effect_id=effect)
            req=request(clip,path,sealed_fits,exp);req["require_sealed_measurement"]=True;plan,effect=attach(req,True);actual=render(c,out/f"sealed-{op}");plans[op]=plan;c("remove_effect",clip_id=clip,effect_id=effect)
            assert np.array_equal(reference.view(np.uint32),actual.view(np.uint32));stats["hard_rgba_words_exact"]+=actual.size
            ref,truth,_=independent(known,op);a=actual[:,:,:,0].astype(np.float64);err=float(np.max(np.abs(a-ref)));motion=float(np.max(np.abs(a-truth)));assert err<2e-6 and motion<.02;stats["hard_max_area_error"]=max(stats["hard_max_area_error"],err);stats["known_motion_max_area_error"]=max(stats["known_motion_max_area_error"],motion)
        req=request(clip,path,sealed_fits);req["require_sealed_measurement"]=True;req["planes"][1]["points"]=ellipse_points();req["planes"][1]["shape_keys"]=[{"t":2/FPS,"points":ellipse_points((1.5,-.75))}];plan,effect=attach(req,True);plans["curved"]=plan;matte=render(c,out/"sealed-curved")
        graph=copy.deepcopy(plan["graph"]);graph["nodes"].append({"id":"warm-grade","type":"grade","inputs":{"source":"__frame__","mask":"joint-roto"},"params":{"gain_rgb":GAIN.tolist()}});graph["output"]="warm-grade";c("add_vfx_graph",clip_id=clip,effect_id=effect,graph=graph,fade=0);grade=render(c,out/"sealed-grade");project=out/"sealed-grade.kimo.json";c("save_project",path=str(project))
    with Kimo(exe=str(binary),timeout=180) as k:k.call("load_project",path=str(project));reload=render(k.call,out/"reloaded-grade");assert np.array_equal(reload.view(np.uint32),grade.view(np.uint32))
    ref,truth,_=independent(known,"subtract",True);a=matte[:,:,:,0].astype(np.float64);stats["curved_max_area_error"]=float(np.max(np.abs(a-ref)));assert stats["curved_max_area_error"]<.002
    expected=sources[:,:,:,:3].astype(np.float64)*(1+a[:,:,:,None]*(GAIN-1));stats["grade_max_rgb_error"]=float(np.max(np.abs(grade[:,:,:,:3]-expected)));assert stats["grade_max_rgb_error"]<3e-6
    for i in range(4):
        outside=a[i]==0;assert np.array_equal(grade[i][outside].view(np.uint32),sources[i][outside].view(np.uint32));stats["outside_unchanged_pixels"].append(int(outside.sum()))
    panel(out,sources,matte,grade,features,stats)
    proof={"binary_sha256":sha(binary),"source_sha256":sha(path),"provenance":PROVENANCE,"scope":"Actual CC0 textures with deliberately authored independent planar motion; private actual sealed measurement and downstream native rendering; not naturally inferred captured geometry or generalized physical tracking truth.","sealed":sealed,"legacy_track_features":legacy_features,"sealed_track_features":features,"legacy_fits":fits,"sealed_fits":sealed_fits,"known_motion":known,"plans":plans,"refusals":refusals,"stats":stats,"independent_reload_exact":True,"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n");print(json.dumps({"stats":stats,"refusals":list(refusals),"source_read_profile":sealed["source_read_profile"],"batch_id":sealed["batch_id"],"panel_sha256":sha(out/"comparison.png")},indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("stock",type=Path);a.add_argument("out",type=Path);p=a.parse_args();run(p.binary.resolve(),p.stock.resolve(),p.out.resolve())

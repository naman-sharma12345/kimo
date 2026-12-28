#!/usr/bin/env python3
"""Actual three independent controlled CC0 motions, one hard + one soft holdout."""
import argparse, json, os, sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
from tracked_plate_insert_soft_stock_proof import oracle, proof_texture, PROFILE, TW, TH
from tracked_plate_insert_stock_proof import prepare, SCREEN, OCC, roi, write_texture
from multi_plane_roto_stock_proof import W,H,STRICT,SHIFTS_BG,SHIFTS_FG,stock_rgb,apply_h,render,display
from planar_donor_stock_proof import encode,ffmpeg,mask,setup,sha
from PIL import Image, ImageDraw, ImageFont

BOX=(51,65,130,126)
MOTIONS=[(0,0),(3,-2),(5,-3),(7,-4)]
BADGE=np.array([[BOX[0],BOX[1]],[BOX[2],BOX[1]],[BOX[2],BOX[3]],[BOX[0],BOX[3]]],np.float64)


def prepare_mixed(stock,out):
    base,masks,_,tex,evidence=prepare(stock,out)
    payload=ffmpeg(["-threads","1","-i",base,"-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
    frames=np.frombuffer(payload,"<u2").reshape(4,H,W,3).copy()
    w,h=BOX[2]-BOX[0],BOX[3]-BOX[1]
    # Pick an actual CC0 patch with reviewed high local detail by measuring
    # simple spatial variation, without generating fake tracking features.
    fg=stock_rgb(stock/"mthood.webm")
    v=fg.astype(np.int64)
    dx=np.abs(v-np.roll(v,1,axis=1)).mean(axis=2)
    dy=np.abs(v-np.roll(v,1,axis=0)).mean(axis=2)
    _,sx,sy=max((float(np.minimum(dx,dy)[y:y+h,x:x+w].sum()),x,y)
                for x in range(0,W-w+1,8) for y in range(0,H-h+1,8))
    patch=fg[sy:sy+h,sx:sx+w]
    mapped={name:[] for name in ("screen","occluder","badge")}
    for i,(mx,my) in enumerate(MOTIONS):
        x,y=BOX[0]+mx,BOX[1]+my
        frames[i,y:y+h,x:x+w]=patch
        for name in ("screen","occluder"):
            mpath=Path(masks[name][i]["visibility"]["path"])
            bits=np.frombuffer(mpath.read_bytes()[16:],"<f4").reshape(H,W,4)[:,:,0].astype(bool)
            bits[y-2:y+h+2,x-2:x+w+2]=False
            mapped[name].append({"frame":i,"visibility":mask(out/f"mixed-{name}-{i}.kimopx",bits)})
        bits=np.zeros((H,W),bool);bits[y+2:y+h-2,x+2:x+w-2]=True
        mapped["badge"].append({"frame":i,"visibility":mask(out/f"mixed-badge-{i}.kimopx",bits)})
    path=out/"three-motions.mkv";encode(path,frames)
    evidence.update({"three_motion_source_sha256":sha(path),"crisp_patch_source":"mthood.webm",
                     "crisp_patch_source_crop":[sx,sy,w,h],"crisp_patch_frame0_bounds":BOX,
                     "crisp_patch_own_motion":MOTIONS,"three_role_visibility":mapped})
    return path,mapped,proof_texture(tex),evidence


def track_three(c,path,masks):
    clip=setup(c,path,4);asset=next(iter(c("get_project")["assets"]))
    c("pin_original_media",asset_ids=[asset])
    x,y,xh,yh=BOX
    third=[(x-2)/W,(y-2)/H,(xh+2)/W,(y-2)/H,(xh+2)/W,(yh+2)/H,(x-2)/W,(yh+2)/H]
    rois={"screen":roi("screen"),"occluder":roi("occluder"),"badge":third}
    batch=c("track_features_masked_set",clip_id=clip,expect_source_sha256=sha(path),start=0,end=3,
            planes=[{"id":n,"roi":r,"masks":masks[n],"max_features":240,"min_distance":4.,
                     "window":5,"levels":2,"fb_threshold_px":.12,"holdout_every":4,"min_train":12,
                     "min_heldout":6,"min_train_hull_fraction":.05,"min_heldout_hull_fraction":.03,
                     "max_heldout_p95_px":STRICT} for n,r in rois.items()])
    assert batch["published"] and batch["plane_count"]==3 and batch["native_decode_launches"]==1
    planes=[];known={}
    for j,(n,shape,disp) in enumerate(zip(rois,[SCREEN,OCC,BADGE],[SHIFTS_BG,SHIFTS_FG,MOTIONS])):
        f=c("fit_track_homography",track_id=batch["planes"][j]["track_id"],corners=rois[n],smooth=0,
            f_scale_px=.05,ransac_threshold_px=.10,min_train=12,max_nfev=150)
        info=c("fit_info",fit_id=f["fit_id"],frames=list(range(4)))
        hs=[np.asarray(r["H_px"]).reshape(3,3) for r in info["frames_data"]]
        errors=[float(np.linalg.norm(apply_h(h,shape)-(shape+disp[i]),axis=1).max()) for i,h in enumerate(hs)]
        assert max(errors)<.10 and f["summary"]["fit_worst_frame_p95_px"]<=STRICT,(n,errors)
        known[n]={"H":[x.tolist() for x in hs],"max_known_px":max(errors),"fit":f}
        planes.append({"id":n,"fit_id":f["fit_id"],"points":[{"x":x/W,"y":y/H} for x,y in shape],"tolerance_px":.001})
    return clip,batch,planes,known


def run(binary,stock,out):
    path,masks,tex,ev=prepare_mixed(stock,out)
    texture=out/"mixed-insert.kimopx";d=write_texture(texture,tex)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(binary),timeout=240) as k:
        c=k.call;clip,batch,planes,known=track_three(c,path,masks)
        source=render(c,out/"host-native")
        req={"target_clip_id":clip,"expect_source_sha256":sha(path),"planes":planes,"screen_id":"screen","texture_path":str(texture),
             "expect_texture_sha256":d,"texture_width":TW,"texture_height":TH,"texture_working_gamut":0,
             "texture_filter":"projected_bilinear_integral","soft_holdouts":PROFILE,"min_heldout":6,
             "max_heldout_p95_px":STRICT,"include_rows":True}
        tool="apply_track_fit_plate_insert";plan=c(tool,**req)
        assert plan["ready"] and plan["measurement_source"]["batch_id"]==batch["batch_id"]
        assert c(tool,**dict(req,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]))["applied"]
        actual=render(c,out/"mixed-native")
        project=out/"mixed-three-motion.kimo";c("save_project",path=str(project))
    rows=[];hard_polys=[]
    for i,ar in enumerate(plan["area_rows"]):
        hs,ho,hb=[np.asarray(known[n]["H"][i]) for n in ("screen","occluder","badge")]
        hard=apply_h(hb,BADGE);hard_polys.append(hard)
        ref,tr,alpha,delta,_=oracle(source[i],tex,hs,ho,hard)
        unprotected,trans0,_,_,_=oracle(source[i],tex,hs,ho)
        err=float(np.max(np.abs(actual[i].astype(np.float64)-ref.astype(np.float64))))
        changed=np.any(actual[i].view("u4")!=unprotected.view("u4"),axis=2)
        crisp=(tr==0)&(trans0>1e-5)
        assert err<2e-6 and changed.sum()>800 and crisp.sum()>800,(i,err,changed.sum(),crisp.sum())
        assert abs(tr.sum()-ar["integrated_holdout_transmission_area"])<2e-7
        assert abs(alpha.sum()-ar["integrated_insert_alpha"])<2e-7
        assert np.array_equal(source[i][tr==0].view("u4"),actual[i][tr==0].view("u4"))
        rows.append({"frame":i,"error":err,"protected_exact":int((tr==0).sum()),"bitwise_matching_rgba_words":int((actual[i].view("u4")==ref.view("u4")).sum()),"additional_crisp_protected_pixels":int(crisp.sum()),"crisp_vs_soft_only_changed_pixels":int(changed.sum()),"independent_refinement":delta})
        print(rows[-1],flush=True)
    im=Image.new("RGB",(692,500),"#141b22");draw=ImageDraw.Draw(im)
    draw.text((16,10),"KIMO / Three measured moving planes",font=ImageFont.load_default(size=21),fill="#e2f1f6")
    for j,i in enumerate([0,3]):
        for k,(name,frame) in enumerate([("Controlled stock / authored crisp outline",source[i]),("Native soft + hard holdout insert",actual[i])]):
            p=display(frame);x=16+340*k;y=78+j*216
            if k==0:
                coords=list(map(tuple,hard_polys[i]));ImageDraw.Draw(p).line(coords+[coords[0]],fill="#ffd468",width=1)
            draw.text((x,y-21),f"{i}  |  {name}",font=ImageFont.load_default(size=13),fill="#b3d0d8");im.paste(p,(x,y))
    draw.text((16,472),"Three authored translations with real CC0 textures; no captured depth or inferred foreground shape.",font=ImageFont.load_default(size=13),fill="#b3d0d8");im.save(out/"comparison.png")
    ev.update({"binary_sha256":sha(binary),"texture_sha256":d,"measurement_source":batch,"known":known,"plan":plan,
               "rows":rows,"native_words":int(actual.size),"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}})
    (out/"proof.json").write_text(json.dumps(ev,indent=2)+"\n")


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for arg in ["binary","stock","out"]:p.add_argument(arg,type=Path)
    a=p.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

#!/usr/bin/env python3
"""Native calibrated refractive replacement; controlled real-stock SDK proof.

Training captures are authored independently from explicit known foreground
radiance, channel transmission and common displaced coordinates. The heldout
textured response uses neither training patterns nor target footage. A
separate NumPy direct bilinear transport oracle evaluates the new target,
not the inferred engine fit. A two-lobe transport with exactly identical
black/white/ramp responses is deliberately rejected by withheld texture.
No assertion of a physically photographed optical calibration.
"""
import argparse
import copy
import json
import os
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
import numpy as np
import OpenEXR
from PIL import Image, ImageDraw, ImageFont
from verified_mesh_warp_stock_proof import author, PROVENANCE, RATE, sha, sdk_read, sdk_write
from planar_donor_stock_proof import ffmpeg

TOOL="replace_verified_refractive_backing_sequence"
W,H,FIRST=160,96,601
N=2
PATTERNS=("black","white","x_ramp","y_ramp")
ROLES=tuple(p+"_backing" for p in PATTERNS)+tuple(p+"_capture" for p in PATTERNS)+("heldout_backing","heldout_capture","target_backing")
GATES=dict(min_transmission=.02,max_training_residual=2e-6,max_holdout_residual=2e-6,min_holdout_separation=.01)


def stock_frame(stock,name,time):
    path=stock/name
    assert sha(path)==PROVENANCE[name]["sha256"]
    raw=ffmpeg(["-threads","1","-ss",time,"-i",path,"-vf",f"scale={W}:{H}:force_original_aspect_ratio=increase:flags=lanczos,crop={W}:{H}",
                "-frames:v","1","-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
    rgb=np.frombuffer(raw,"<u2").reshape(H,W,3).astype(np.float64)/65535.
    return np.where(rgb<.081,rgb/4.5,((rgb+.099)/1.099)**(1/.45)).astype(np.float32)


def opaque(rgb):
    return np.dstack([rgb,np.ones(rgb.shape[:2],np.float32)]).astype(np.float32)


def bilinear(image,q):
    # Explicit direct float64 weighted sum of four samples. The known
    # physical response is authored independently from the engine fit.
    a=image[:,:,:3].astype(np.float64)
    x=q[...,0];y=q[...,1]
    assert np.all(x>=0.) and np.all(y>=0.) and np.all(x<=W-1) and np.all(y<=H-1)
    x0=np.floor(x).astype(np.int64); y0=np.floor(y).astype(np.int64)
    x1=np.minimum(x0+1,W-1);y1=np.minimum(y0+1,H-1)
    u=(x-x0)[...,None];v=(y-y0)[...,None]
    return a[y0,x0]*(1-u)*(1-v)+a[y0,x1]*u*(1-v)+a[y1,x0]*(1-u)*v+a[y1,x1]*u*v


def transport(background,p,t,q):
    return opaque((p+t*bilinear(background,q)).astype(np.float32))


def fixture(stock):
    ys,xs=np.mgrid[:H,:W]; coords=np.stack([xs,ys],axis=-1).astype(np.float64)
    patterns=[opaque(np.repeat(v[:,:,None],3,axis=2)) for v in (np.zeros((H,W)),np.ones((H,W)),xs/256.,ys/128.)]
    all_frames={r:[] for r in ROLES};models=[]
    for i in range(N):
        target=stock_frame(stock,"speedboat.webm" if i==0 else "mthood.webm",.9+i*.4)
        independent=stock_frame(stock,"mthood.webm" if i==0 else "speedboat.webm",1.8+i*.7)
        # Distinct spatially nonlinear heldout textured calibration plate.
        # Deliberately expanded signed/HDR instrument colors distinguish
        # every transmitting response from the four fitted references.
        stripe_x=((xs+i)%2).astype(np.float64);stripe_y=((ys+i)%2).astype(np.float64)
        held_rgb=np.stack([-.35-.2*independent[:,:,0]-.30*stripe_x-.35*stripe_y,
                           1.25+.25*independent[:,:,1]+.4*stripe_x+.4*stripe_y,
                           .16+.25*independent[:,:,2]-.35*stripe_x+.35*stripe_y],axis=-1)
        held=opaque(held_rgb)
        p=np.zeros((H,W,3));t=np.ones_like(p);q=coords.copy()
        dx=(xs-(78+i*8))/51.
        dy=(ys-(47-i*2))/32.
        r=np.hypot(dx,dy)
        glass=r<.91
        rim=(r>=.91)&(r<1.01)
        curve=np.maximum(0.,1.-r*r)
        # Authored warped glass sheet; dyadic fractional displacements make
        # the calibration ramps representable exactly, not a free pass to
        # change the acceptance tolerance.
        q[...,0][glass]+=np.round((14.*dx*curve + 5*np.sin(ys*.13+i))*8)[glass]/8.
        q[...,1][glass]+=np.round((10.*dy*curve + 3.*np.cos(xs*.11))*8)[glass]/8.
        t[glass]=[.75,.8125,.9375]
        p[glass]=[.0625,-.03125,.125]
        highlight=glass&(dx<-.55)&(np.abs(dy)<.46)
        p[highlight]=[1.25,.625,.1875]
        partial=glass&(dx>.25)&(dy>.31)
        t[partial,0]=0.;p[partial,0]=-.25
        p[rim]=[.0625,.125,.1875];t[rim]=0.
        # Protected whole exterior includes signed zero, signed HDR
        # graphic pixels. They must not be constrained/clamped as display.
        target[3:6,7:34]=[-.375,1.375,2.5]
        target[0,0,0]=np.float32(-0.)
        target=opaque(target)
        for j,pat in enumerate(PATTERNS):
            all_frames[pat+"_backing"].append(patterns[j])
            all_frames[pat+"_capture"].append(transport(patterns[j],p,t,q))
        all_frames["heldout_backing"].append(held)
        all_frames["heldout_capture"].append(transport(held,p,t,q))
        all_frames["target_backing"].append(target)
        models.append((p,t,q,glass,rim,coords))
    return all_frames,models


def write_inputs(out,all_frames):
    src=out/"reviewed-inputs";src.mkdir()
    authored={}
    for role,frames in all_frames.items():
        m,decoded,_=author(src/role,frames,first=FIRST)
        assert all(np.array_equal(a.view("u4"),b.view("u4")) for a,b in zip(frames,decoded))
        authored[role]={"directory":str(m.parent),"manifest_sha256":sha(m)}
    return authored


def read_output(d):
    m=json.loads((d/"manifest.json").read_text())
    assert m["storage"]=="float32" and m["alpha"]=="straight" and m["rate"]=={"num":RATE[0],"den":RATE[1]}
    result=[]
    for i,row in enumerate(m["frames"]):
        p=d/row["file"]; img,h=sdk_read(p)
        assert p.stat().st_size==row["bytes"] and sha(p)==row["sha256"]
        assert h["kimoAlphaMode"]=="straight" and h["kimoPlateFrame"]==FIRST+i
        assert h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1]
        assert np.all(img[:,:,3]==1.) and np.all(np.isfinite(img))
        result.append(img)
    return result


def display(img):
    rgb=np.clip(img[:,:,:3].astype(np.float64),0,1)
    rgb=np.where(rgb<.0031308,12.92*rgb,1.055*np.power(rgb,1/2.4)-.055)
    return Image.fromarray(np.round(255*rgb).astype(np.uint8),"RGB")


def panel(out,frames,native,models,stats):
    im=Image.new("RGB",(1000,560),"#0f1924");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=23);body=ImageFont.load_default(size=15)
    d.text((15,11),"KIMO / Capture-calibrated refractive replacement",fill="#e9f4fa",font=title)
    d.text((15,43),"Actual native EXRs | controlled shared point-remap, colored transmission, foreground contribution",fill="#a9c9dd",font=body)
    for i in range(N):
        p,t,q,glass,rim,coords=models[i];y=100+i*222
        src=frames["target_backing"][i]
        same_pixel=transport(src,p,t,coords)
        for j,(label,a) in enumerate([("New CC0 target",src),("No displaced backdrop (control)",same_pixel),("Native calibrated refraction",native[i])]):
            x=15+j*329;d.text((x,y-21),label,fill="#dcecf5",font=body)
            im.paste(display(a).resize((316,190),Image.Resampling.LANCZOS),(x,y))
    d.text((15,540),f"All native FLOAT words checked; max abs error {stats['max_rgba_error']:.3g} | display-only clipping for PNG.",fill="#a3e3d1",font=body)
    im.save(out/"comparison.png")


def run(binary,stock,out):
    out.mkdir()
    frames,models=fixture(stock)
    roles=write_inputs(out,frames)
    req=dict(inputs=roles,dest_dir=str(out/"native"),**GATES)
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    refusals={};rows=[]
    with Kimo(exe=str(binary),timeout=360) as k:
        c=k.call
        def reject(label,needle,args):
            before=c("get_project")
            dest=Path(args["dest_dir"]);listing={f.name for f in out.iterdir()}
            old=sha(dest/"manifest.json") if dest.exists() else None
            try:c(TOOL,**args)
            except KimoError as e:
                assert needle in str(e),(label,str(e));refusals[label]=str(e)
            else:raise AssertionError("unexpected "+label)
            assert c("get_project")==before
            assert {f.name for f in out.iterdir()}==listing
            if old is not None:assert sha(dest/"manifest.json")==old
        def variant(label,role,images,first=FIRST):
            m,_,_=author(out/("altered-"+label),images,first=first)
            arg=copy.deepcopy(req);arg["dest_dir"]=str(out/("refused-"+label))
            arg["inputs"][role]={"directory":str(m.parent),"manifest_sha256":sha(m)}
            return arg
        bad=copy.deepcopy(req);bad["inputs"]["black_backing"]["manifest_sha256"]="0"*64
        reject("bad_manifest","manifest SHA",bad)
        bad=copy.deepcopy(req);bad["inputs"]["heldout_backing"]=bad["inputs"]["target_backing"]
        reject("duplicate_role","different actual canonical",bad)
        bad=copy.deepcopy(req);bad["max_holdout_residual"]=.01;bad["min_holdout_separation"]=.01
        reject("invalid_review_gate","thresholds",bad)
        reject("mismatched_clock_number","frame numbers",variant("number","target_backing",frames["target_backing"],FIRST+1))
        reject("identical_decoded_target","distinct decoded",variant("duplicated-texture","target_backing",frames["heldout_backing"]))
        bad=[v.copy() for v in frames["x_ramp_backing"]];bad[0][3,4,1]+=.125
        reject("wrong_calibration_ramp","exact authored pattern",variant("ramp","x_ramp_backing",bad))
        bad=[v.copy() for v in frames["white_capture"]];bad[0][0,0,0]=.005
        reject("weak_channel","underidentified",variant("weak","white_capture",bad))
        bad=[v.copy() for v in frames["x_ramp_capture"]];bad[0][10,10,2]+=.025
        reject("chromatic_coordinate","training residual",variant("chromatic","x_ramp_capture",bad))
        bad=[v.copy() for v in frames["x_ramp_capture"]];bad[0][0,0,:3]=-.25
        reject("outside_source","outside fully supported",variant("outside","x_ramp_capture",bad))
        # Large additive HDR can erase coordinate evidence in recorded
        # FLOAT32 ramp differences, despite a perfect common-coordinate
        # residual. A valid tiny movement cannot be claimed in this case.
        arg=copy.deepcopy(req);arg["dest_dir"]=str(out/"refused-precision")
        for role in PATTERNS:
            name=role+"_capture";altered=[v.copy() for v in frames[name]]
            altered[0][0,0,:3]=65536.+(.25 if role=="white" else 0.)
            m,_,_=author(out/("precision-"+name),altered,first=FIRST)
            arg["inputs"][name]={"directory":str(m.parent),"manifest_sha256":sha(m)}
        reject("underresolved_hdr_coordinate","FLOAT32 capture rounding",arg)
        # A textured heldout is required even if a constant response is distinct
        # from every calibration level.
        const=[opaque(np.broadcast_to([-.6,1.3,.7],(H,W,3))) for _ in range(N)]
        reject("affine_holdout","non-affine texture",variant("constant","heldout_backing",const))
        # Withheld texture elsewhere on the raster is insufficient. These
        # matching withheld captures look at a locally flat patch despite
        # the rest of the chart retaining rich non-affine texture.
        flat=[v.copy() for v in frames["heldout_backing"]]
        flat[0][:10,:10,:3]=[-.6,1.3,.7]
        flat_capture=[transport(b,p,t,q) for b,(p,t,q,_,_,_) in zip(flat,models)]
        arg=variant("local-flat","heldout_backing",flat)
        m,_,_=author(out/"altered-local-flat-capture",flat_capture,first=FIRST)
        arg["inputs"]["heldout_capture"]={"directory":str(m.parent),"manifest_sha256":sha(m)}
        reject("locally_flat_holdout","locally informative",arg)
        # Two separate displaced rays: their mean coordinate predicts all four
        # affine training responses exactly, but cannot predict general texture.
        p,t,q,glass,rim,_=models[-1];held=frames["heldout_backing"][-1]
        ql=q.copy();qr=q.copy();eligible=glass&(q[...,0]>2)&(q[...,0]<W-3)
        ql[...,0][eligible]-=1.5;qr[...,0][eligible]+=1.5
        alt=(bilinear(held,ql)+bilinear(held,qr))*.5
        for role in PATTERNS:
            pattern=frames[role+"_backing"][-1]
            actual=.5*(bilinear(pattern,ql)+bilinear(pattern,qr))
            assert np.array_equal(actual,bilinear(pattern,q)),role
        response=opaque(p+t*alt);base=frames["heldout_capture"][-1]
        discrepancy=np.max(np.abs(response.astype(float)-base),axis=-1)*eligible
        y,x=np.unravel_index(np.argmax(discrepancy),discrepancy.shape)
        assert discrepancy[y,x]>.03
        bad=[v.copy() for v in frames["heldout_capture"]];bad[-1][y,x]=response[y,x]
        reject("two_lobe_late_capture","heldout textured capture residual",variant("two-lobe","heldout_capture",bad))
        # Full source identity: a correctly formed same-size/mtime modified
        # SDK original is not the reviewed input, even if last frame.
        target=Path(roles["target_backing"]["directory"])/f"frame_{FIRST+N-1:08d}.exr"
        old=target.read_bytes();st=target.stat()
        decoy=frames["target_backing"][-1].copy();decoy[4,4,0]+=.125
        try:
            sdk_write(target,decoy,FIRST+N-1);assert target.stat().st_size==st.st_size
            os.utime(target,ns=(st.st_atime_ns,st.st_mtime_ns))
            reject("same_stat_source_substitution","reviewed SHA256",req)
        finally:
            target.write_bytes(old);os.utime(target,ns=(st.st_atime_ns,st.st_mtime_ns))
        bad=[v.copy() for v in frames["target_backing"]];bad[-1][x%H,y%W,3]=.5
        reject("late_nonopaque","alpha must be exactly one",variant("alpha","target_backing",bad))
        before=c("get_project");reply=c(TOOL,**req);assert c("get_project")==before and reply["published"]
        native=read_output(out/"native")
        assert reply["receipt"]["manifest_sha256"]==sha(out/"native"/"manifest.json")
        reject("existing_destination","already exists",req)
        for i,(got,m) in enumerate(zip(native,reply["frame_metrics"])):
            p,t,q,glass,rim,coords=models[i];target=frames["target_backing"][i]
            ref=transport(target,p,t,q);identity=~(glass|rim)
            # Independent direct compositing has +0 for -0 when foreground
            # is exactly zero: canonical identity must instead copy words.
            ref[identity]=target[identity]
            err=float(np.max(np.abs(got.astype(np.float64)-ref)))
            assert err<2e-6 and np.array_equal(got[identity].view("u4"),target[identity].view("u4"))
            assert np.array_equal(got[rim,:3].view("u4"),p[rim].astype(np.float32).view("u4"))
            assert m["opaque_pixels"]==int(rim.sum()) and m["exact_identity_pixels"]==int(identity.sum())
            assert m["max_holdout_residual"]<=GATES["max_holdout_residual"] and m["max_training_residual"]<=GATES["max_training_residual"]
            control=transport(target,p,t,coords)
            change=float(np.max(np.abs(got.astype(float)-control)))
            assert change>.03
            rows.append(dict(frame=FIRST+i,words=int(ref.size),exact_words=int((got.view("u4")==ref.view("u4")).sum()),
                             max_rgba_error=err,identity_pixels=int(identity.sum()),known_displaced_pixels=int(glass.sum()),
                             max_difference_from_same_pixel_model=change,**m))
        assert np.min(np.stack(native)[:,:,:,:3])<0. and np.max(np.stack(native)[:,:,:,:3])>1.
        c("new_project",width=W,height=H,fps=RATE[0]/RATE[1])
        c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
        c("set_color_pipeline",settings={"enabled":True,"working_gamut":0,"input_gamut":0,"input_transfer":0,
                                            "tone_map":False,"gamut_compress":False,"reference_white":100.})
        tr=c("add_track")["track_id"]
        ingest=c("ingest_verified_exr_sequence",directory=str(out/"native"),manifest_sha256=reply["receipt"]["manifest_sha256"],track_id=tr,record_start_frame=0)
        assert len(ingest["frames"])==N and c("verify_original_media")["verified"]==N
    stats={"max_rgba_error":max(r["max_rgba_error"] for r in rows),"native_words":sum(r["words"] for r in rows),
           "exact_words":sum(r["exact_words"] for r in rows),"verified_import_frames":N,
           "heldout_two_lobe_mismatch":float(discrepancy[y,x]),"heldout_two_lobe_refused_at":[int(x),int(y)]}
    panel(out,frames,native,models,stats)
    proof={"binary_sha256":sha(binary),"sdk":OpenEXR.__version__,"stock_provenance":PROVENANCE,"rows":rows,"stats":stats,
           "native_receipt":reply,"refusals":refusals,"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps({k:v for k,v in proof.items() if k not in ("native_receipt","files_sha256")},indent=2))


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    for n in ("binary","stock","out"):ap.add_argument(n,type=Path)
    a=ap.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

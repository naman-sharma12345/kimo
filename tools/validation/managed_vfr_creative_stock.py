"""Independent signed FLOAT32 creative VFR proof on CC0 stock and authored source codes.

The oracle starts at original native YUV, derives the held sample using exact
rationals and evaluates each graded, cropped, alpha-associated or straight
output texel. Screenshots are display-only and not the numerical reference.
"""
import argparse
from bisect import bisect_right
from copy import deepcopy
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path

import numpy as np
import OpenEXR as exr
from PIL import Image, ImageDraw

from managed_native_vfr_stock import (
    ACESCG, REC709, RATE, START, LENGTH, append_padding, expected, inventory,
    make_synthetic, rec709_native, sec, settings,
)
from verified_vfr_stock import Kimo, KimoError, author, file_sha, show

GRADE = dict(exposure=1., gain_r=1.75, gain_g=1.125, gain_b=.75, offset=-.03125,
             contrast=1., saturation=1.)
GAINS = np.array([GRADE["gain_" + k] for k in "rgb"], dtype=np.float64)

def checked_refusal(k, command, reason, **args):
    """Require the intended refusal, not an unrelated I/O or argument failure."""
    before = k.call("get_project")
    try:
        k.call(command, **args)
    except KimoError as e:
        assert reason.lower() in str(e).lower(), (command, reason, str(e))
        assert k.call("get_project") == before, "refused edit changed project"
        return {"tool": command, "message": e.text, "code": e.code}
    raise AssertionError((command, "unexpected success", args))

def pixels(path, gamut, mode=None, frame=None):
    with exr.File(str(path), separate_channels=True) as f:
        h, channels = f.header(), f.channels()
        assert set(channels) == set("RGBA")
        assert all(c.pixels.dtype == np.float32 for c in channels.values())
        np.testing.assert_allclose(h["chromaticities"],
                                   (REC709 if gamut == 0 else ACESCG).ravel(), rtol=0, atol=1e-6)
        assert h["whiteLuminance"] == 100. and h["pixelAspectRatio"] == 1.
        if mode is not None:
            assert h["kimoAlphaMode"] == mode and h["kimoTimelineFrame"] == frame
            assert h["kimoProjectFps"] == float(RATE)
            assert abs(h["kimoTimelineSeconds"] - sec(frame)) < 3*np.spacing(sec(frame))
        return np.stack([channels[c].pixels.copy() for c in "RGBA"], axis=-1)

def oracle(frame, dx, dy, opacity, mode):
    """Window intersection using integer half-open rectangles, no image resampler."""
    h,w,_=frame.shape
    placed=np.zeros_like(frame)
    x0,x1=max(0,dx),min(w,w+dx)
    y0,y1=max(0,dy),min(h,h+dy)
    a=np.float32(opacity)
    if x1>x0 and y1>y0:
        rgb=frame[y0-dy:y1-dy,x0-dx:x1-dx,:3].astype(np.float64)
        grade=(rgb * (2.**GRADE["exposure"]) * GAINS + GRADE["offset"]).astype(np.float32)
        associated=grade*a
        placed[y0:y1,x0:x1,:3] = (associated.astype(np.float64)/float(a)).astype(np.float32) if mode=="straight" and a else associated
        placed[y0:y1,x0:x1,3]=a
    if mode=="opaque": placed[...,3]=1.
    return placed

def compare(got, want, label):
    assert got.shape==want.shape and np.isfinite(got).all(), label
    assert np.array_equal(got[...,3],want[...,3]), (label,"coverage differs")
    blank=want[...,3]==0
    assert np.array_equal(got[blank],want[blank]), (label,"nonempty hard crop")
    # Both oracle and native end each declared stage with a FLOAT32 store.
    # Compare every RGBA word; tolerate at most two FLOAT32 ULPs for the
    # SDK-independent YUV/chromaticity operation on a different architecture.
    err=np.abs(got.astype(np.float64)-want)
    bound=2*np.abs(np.spacing(want)).astype(np.float64)
    assert np.all(err<=bound),(label, float(err.max()), int(np.count_nonzero(err>bound)))
    return {"rgba_bytes":int(got.nbytes),"unequal_words":int(np.count_nonzero(got!=want)),
            "max_error":float(err.max()),"negative_rgb":int((got[...,:3]<0).sum()),
            "overunity_rgb":int((got[...,:3]>1).sum()),"transparent_pixels":int(blank.sum()),
            "rgb_min":float(got[...,:3].min()),"rgb_max":float(got[...,:3].max()),
            "rgba_sha256":hashlib.sha256(got.tobytes()).hexdigest()}

def sequence(k, folder, gamut, mode, first, count, frames, ordinals, dx,dy,opacity):
    r=k.call("export_scene_linear_exr_sequence",dest_dir=str(folder),start_frame=first,
             frame_count=count,alpha_mode=mode)
    mf=folder/"manifest.json"
    assert file_sha(mf)==r["manifest_sha256"]
    m=json.loads(mf.read_text())
    assert (m["start_frame"],m["frame_count"],m["end_frame_exclusive"],m["alpha_mode"],
            m["working_gamut"],m["sample_type"])==(first,count,first+count,mode,gamut,"FLOAT32")
    assert m["output_transform_applied"] is False and m["working_domain"]=="scene_linear"
    reports=[]
    assert len(m["frames"])==count
    for rf,item in zip(range(first,first+count),m["frames"],strict=True):
        p=folder/item["file"]
        assert item["frame"]==rf and file_sha(p)==item["sha256"]
        got=pixels(p,gamut,mode,rf);j=ordinals[rf-START]
        reports.append(dict(record=rf,native_ordinal=j,**compare(got,oracle(frames[j],dx,dy,opacity,mode),p)))
    return reports

def setup(k, src, w,h,gamut,source_in):
    k.call("new_project",width=w,height=h,fps=float(RATE),render_quality="current")
    k.call("project_set",auto_motion_blur=0)
    asset=k.call("import_media",path=str(src))["asset_id"]
    track=k.call("add_track")["track_id"]
    clip=k.call("add_clip",track_id=track,source_type="media",asset_id=asset,
                start=sec(START),duration=sec(LENGTH),in_point=source_in/1000)["clip_id"]
    k.call("set_color_pipeline",settings=settings(gamut))
    r=k.call("set_original_vfr_conform",asset_id=asset,enabled=True)
    assert r["original_sha256"]==file_sha(src)
    return asset,clip

def prop(k,clip,key,value):
    k.call("set_property",clip_id=clip,property=key,value=value)

def precision_trial(k, folder, clip, effect, input_rgb, gamut, rf):
    """One channel vanishes *with sign*, another is tiny, beside >1 light."""
    folder.mkdir()
    gain=[0.,1.e-24,100.]
    for key,value in dict(exposure=0.,offset=0.,gain_r=gain[0],gain_g=gain[1],gain_b=gain[2]).items():
        k.call("set_effect_param",clip_id=clip,effect_id=effect,param=key,value=value)
    prop(k,clip,"opacity",1.)
    source=(input_rgb[...,:3].astype(np.float64)*np.asarray(gain,dtype=np.float32).astype(np.float64)).astype(np.float32)
    h,w,_=source.shape
    result={}
    for x,y,name in [(0,0,"identity"),(-13,7,"translated")]:
        prop(k,clip,"x",x);prop(k,clip,"y",y)
        target=folder/name
        k.call("export_scene_linear_exr_sequence",dest_dir=str(target),alpha_mode="associated",start_frame=rf,frame_count=1)
        got=pixels(target/f"frame_{rf:08}.exr",gamut,"associated",rf)
        x0,x1=max(0,x),min(w,w+x);y0,y1=max(0,y),min(h,h+y)
        want=np.zeros_like(got);want[y0:y1,x0:x1,:3]=source[y0-y:y1-y,x0-x:x1-x]
        want[y0:y1,x0:x1,3]=1.
        negzero=(want[:,:,0]==0.)&np.signbit(want[:,:,0])
        tiny=(want[:,:,1]<0.)&(np.abs(want[:,:,1])<1.e-20)
        assert np.count_nonzero(negzero)>0 and np.count_nonzero(tiny)>0 and np.max(want[:,:,2])>100
        words=got.view(np.uint32)!=want.view(np.uint32)
        stats={"pixels":w*h,"mismatched_words":int(words.sum()),"mismatched_sign_on_negative_zero":int(np.count_nonzero(negzero & ~np.signbit(got[:,:,0]))),
               "negative_zero_words":int(negzero.sum()),"tiny_negative_words":int(tiny.sum()),"brightest_channel":float(want[...,2].max())}
        print(name,"precision",stats,flush=True)
        assert not words.any(), (name,stats)
        result[name]=stats
    return result

def proof(engine, src, folder, w,h,source_in,gamut,dx,dy,opacity,expected_pts,end,baseline):
    folder.mkdir()
    native,rows,pts=inventory(src,w,h)
    assert pts==expected_pts and pts[-1]<end
    n=w*h*3//2
    frames=[expected(rec709_native(native[i*n:(i+1)*n],w,h),gamut) for i in range(len(pts))]
    ticks=[Fraction(source_in)+Fraction(i*1000)/RATE for i in range(LENGTH)]
    ordinals=[bisect_right(pts,tick)-1 for tick in ticks]
    assert all(0<=j<len(pts) and pts[j]<=t<(pts[j+1] if j+1<len(pts) else end)
               for t,j in zip(ticks,ordinals))
    result={"source_sha256":file_sha(src),"native_YUV_bytes":len(native),"native_PTS":pts,
            "source_ticks_at_record":[str(v) for v in ticks],"native_ordinals":ordinals,
            "gamut":gamut,"pixel_translation":[dx,dy],"opacity":opacity,"grade":GRADE}
    with Kimo(str(engine)) as k:
        asset,clip=setup(k,src,w,h,gamut,source_in)
        rf=START+8; j=ordinals[rf-START]
        plain=folder/"original-working.exr";k.call("render_float_exr",time=sec(rf),path=str(plain))
        result["plain_W28"]=compare(pixels(plain,gamut),frames[j],"unmodified W28")
        plain_doc=folder/"plain.kimo";k.call("save_project",path=str(plain_doc))
        before=json.loads(plain_doc.read_text()); assert before["kimo"]["schema_version"]==26
        if baseline:
            result["W28_refusal"]=checked_refusal(k,"set_property","plain forward",clip_id=clip,property="x",value=dx)
            return result
        for key,value in [("x",dx),("y",dy),("opacity",opacity)]:prop(k,clip,key,value)
        effect=k.call("add_managed_linear_effect",clip_id=clip,kind="linear_grade",params=GRADE)["effect_id"]
        outputs={}
        for mode in ("associated","straight"):
            outputs[mode]=sequence(k,folder/mode,gamut,mode,START,LENGTH,frames,ordinals,dx,dy,opacity)
        direct=folder/"graded-over-black.exr"
        k.call("render_float_exr",time=sec(rf),path=str(direct))
        outputs["opaque_still"]=compare(pixels(direct,gamut),oracle(frames[j],dx,dy,opacity,"opaque"),"opaque ordinary still")
        # With an already warm raw window change spatial placement over the
        # left and lower canvas edges; test the fully clipped boundary too.
        for x,y,a,name in [(-dx,-dy,.75,"opposite"),(w,0,1.,"offscreen"),(0,0,0.,"zero-opacity"),(0,0,2.**-25,"small-opacity")]:
            for key,value in [("x",x),("y",y),("opacity",a)]:prop(k,clip,key,value)
            outputs[name]=sequence(k,folder/name,gamut,"straight",rf,1,frames,ordinals,x,y,a)
        for key,value in [("x",dx),("y",dy),("opacity",opacity)]:prop(k,clip,key,value)
        if gamut==3:
            outputs["precision"]=precision_trial(k,folder/"precision",clip,effect,frames[j],gamut,rf)
            for key,value in GRADE.items():
                k.call("set_effect_param",clip_id=clip,effect_id=effect,param=key,value=value)
            for key,value in [("x",dx),("y",dy),("opacity",opacity)]:prop(k,clip,key,value)
        right=k.call("split_clip",clip_id=clip,at=sec(START+7))["right_clip_id"]
        saved=folder/"creative-split.kimo";k.call("save_project",path=str(saved))
        project=json.loads(saved.read_text())
        assert project["kimo"]["schema_version"]==27
        binding=project["editorial"]["original_vfr"][asset]
        assert binding==before["editorial"]["original_vfr"][asset]
        assert binding["presentation_ticks"]==pts and binding["exclusive_end_tick"]==end
        assert binding["native_yuv420p_frame_sha256"]==[r[2] for r in rows]
        k.call("load_project",path=str(saved))
        outputs["split_reopen"]=sequence(k,folder/"split-reopen",gamut,"associated",START,LENGTH,frames,ordinals,dx,dy,opacity)
        assert [v["rgba_sha256"] for v in outputs["split_reopen"]]==[v["rgba_sha256"] for v in outputs["associated"]]
        rejected={}
        for key,value,reason in [("x",.5,"integer"),("y",h+1,"integer"),("opacity",-1.,"opacity"),
                                 ("scale",.5,"unity scale"),("rotation",90,"plain forward"),("input_transfer",8,"plain forward")]:
            rejected[key]=checked_refusal(k,"set_property",reason,clip_id=clip,property=key,value=value)
        rejected["keyed_translation"]=checked_refusal(k,"set_keyframe","integer",clip_id=clip,property="x",value=0,time=0)
        for param,value in [("contrast",1.01),("saturation",.99),("exposure",21),("offset",-17),("gain_b",101)]:
            rejected[param]=checked_refusal(k,"set_effect_param","static affine",clip_id=clip,effect_id=effect,param=param,value=value)
        rejected["keyed_grade"]=checked_refusal(k,"set_keyframe","static affine",clip_id=clip,effect_id=effect,property="exposure",time=0,value=1)
        rejected["stack"]=checked_refusal(k,"add_managed_linear_effect","at most one",clip_id=clip,kind="linear_grade")
        rejected["gamut"]=checked_refusal(k,"set_color_pipeline","matching working gamut",settings=settings(3 if gamut==0 else 0))
        rejected["unmanaged"]=checked_refusal(k,"set_color_pipeline","plain forward",settings={"enabled":False})
        rejected["shutter"]=checked_refusal(k,"project_set","auto_motion_blur=0",auto_motion_blur=180)
        rejected["retime"]=checked_refusal(k,"set_speed","canonical forward rational",clip_id=clip,speed=1.0000000000000002)
        rejected["blend"]=checked_refusal(k,"set_blend","plain forward",clip_id=clip,mode="multiply")
        for key,reason in [("old_schema","schema_version 27"),("wrong_grade_gamut","matching working gamut"),
                           ("hidden_reference","no refs"),("mask","no clip masks"),("parent","parent source"),
                           ("animated_expr","integer"),("missing_scale","unity scale")]:
            bad=deepcopy(project)
            c=bad["tracks"][0]["clips"][0];fx=c["effects"][0]
            if key=="old_schema": bad["kimo"]["schema_version"]=26
            elif key=="wrong_grade_gamut": fx["params"]["gamut"]["base"]=3 if gamut==0 else 0
            elif key=="hidden_reference": fx["strings"]["wrapper_working_gamut"]=str(gamut)
            elif key=="mask": c["mask"]={"shape":"rect","props":{},"invert":False}
            elif key=="parent": c["parent"]=right
            elif key=="animated_expr":c["props"]["x"]["expr"]=[{"op":"sin","freq":1,"amp":1,"phase":0}]
            elif key=="missing_scale": del c["props"]["scale"]
            bad_file=folder/(key+".kimo");bad_file.write_text(json.dumps(bad))
            rejected[key]=checked_refusal(k,"load_project",reason,path=str(bad_file))
        original=src.read_bytes();st=src.stat();prior=file_sha(direct)
        try:
            stale=bytearray(original);stale[-1]^=1;src.write_bytes(stale)
            os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
            assert src.stat().st_size==st.st_size and src.stat().st_mtime_ns==st.st_mtime_ns
            rejected["same_stat_still"]=checked_refusal(k,"render_float_exr","changed",time=sec(rf),path=str(direct))
            unpublished=folder/"stale-sequence"
            rejected["same_stat_sequence"]=checked_refusal(k,"export_scene_linear_exr_sequence","changed",
                                    dest_dir=str(unpublished),alpha_mode="associated",start_frame=rf,frame_count=1)
            assert file_sha(direct)==prior and not unpublished.exists()
        finally:
            src.write_bytes(original);os.utime(src,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert file_sha(src)==result["source_sha256"]
        result.update(outputs=outputs,refusals=rejected)
        # Explicit restoration must require no provenance/schema inflation.
        k.call("load_project",path=str(plain_doc))
        p=folder/"restored-W28.exr"; k.call("render_float_exr",time=sec(rf),path=str(p))
        assert np.array_equal(pixels(p,gamut),pixels(plain,gamut))
    return result

def panel(out):
    original=pixels(out/"stock"/"original-working.exr",0)
    placed=pixels(out/"stock"/"associated"/f"frame_{START+8:08}.exr",0,"associated",START+8)
    straight=pixels(out/"stock"/"straight"/f"frame_{START+8:08}.exr",0,"straight",START+8)
    h,w,_=original.shape
    y,x=np.indices((h,w));checker=np.where(((x//12+y//12)%2)[...,None],.42,.16)
    visible=placed[...,:3]+(1.-placed[...,3,None])*checker
    render=Image.new("RGB",(w*3,h+73),(22,27,34));d=ImageDraw.Draw(render)
    for i,(rgb,title) in enumerate([(original[...,:3],"Original verified stock"),
         (straight[...,:3],"Graded straight RGB | hard crop"),(visible,"Associated over checker | 37.5% opacity")]):
        gamma=np.where(rgb<=.0031308,12.92*rgb,1.055*np.maximum(rgb,0)**(1/2.4)-.055)
        render.paste(Image.fromarray((np.clip(gamma,0,1)*255+.5).astype(np.uint8)),(i*w,0))
        d.text((i*w+6,h+7),title,fill="white")
    d.text((6,h+29),"Same native presentation interval | Rec.709 scene-linear | +1 stop, RGB gain, offset, +17 / -11 px",fill=(194,212,228))
    d.text((6,h+49),"Preview is display-clipped; signed, over-white and fractional coverage are verified in the underlying FLOAT32 EXRs.",fill=(194,212,228))
    out_path=out/"creative-vfr-real-stock-panel.png";render.save(out_path);return file_sha(out_path)

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    for key in ("engine","stock","out"):ap.add_argument("--"+key,required=True,type=Path)
    ap.add_argument("--baseline-refusal-only",action="store_true")
    ap.add_argument("--precision-only",action="store_true",help="fast synthetic signed-zero/tiny-color adversary")
    a=ap.parse_args();out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    stock=a.stock.resolve();engine=a.engine.resolve()
    assert hashlib.sha1(stock.read_bytes()).hexdigest()=="c696ff910e3b1f0812b418f39902f472d5be1b8b"
    if a.precision_only:
        src=out/"signed.mp4";make_synthetic(src,96,64)
        native,rows,pts=inventory(src,96,64);rf=START+8
        j=bisect_right(pts,Fraction(123)+Fraction((rf-START)*1000)/RATE)-1
        n=96*64*3//2;f=expected(rec709_native(native[j*n:(j+1)*n],96,64),3)
        with Kimo(str(engine)) as k:
            _,clip=setup(k,src,96,64,3,123)
            effect=k.call("add_managed_linear_effect",clip_id=clip,kind="linear_grade",params=GRADE)["effect_id"]
            receipt=precision_trial(k,out/"precision",clip,effect,f,3,rf)
        (out/"proof.json").write_text(json.dumps(receipt,indent=2));return
    real=out/"reviewed-stock.mp4";author(stock,real);append_padding(real)
    synth=out/"signed-chroma.mp4";make_synthetic(synth,96,64);append_padding(synth)
    pts=[r["best_effort_timestamp"] for r in show(stock)["frames"][:24]]
    assert pts[11:13]==[440,520]
    result={"engine_sha256":file_sha(engine),"openexr_sdk":exr.__version__,"CC0_stock_sha256":file_sha(stock),
            "baseline_refusal_only":a.baseline_refusal_only}
    result["stock"]=proof(engine,real,out/"stock",320,180,137,0,17,-11,.375,pts,1000,a.baseline_refusal_only)
    result["synthetic"]=proof(engine,synth,out/"synthetic",96,64,123,3,-13,7,.625,
                              [i*40 for i in range(30) if i not in (4,12)],1200,a.baseline_refusal_only)
    if not a.baseline_refusal_only:
        for case in ("stock","synthetic"):
            rows=result[case]["outputs"]["straight"]
            assert sum(r["negative_rgb"] for r in rows)>0 and sum(r["overunity_rgb"] for r in rows)>0
        result["panel_sha256"]=panel(out)
    (out/"proof.json").write_text(json.dumps(result,indent=2))
    print(json.dumps({k:v for k,v in result.items() if k not in ("stock","synthetic")}))
    print("proof sha256",file_sha(out/"proof.json"))
if __name__=="__main__":main()

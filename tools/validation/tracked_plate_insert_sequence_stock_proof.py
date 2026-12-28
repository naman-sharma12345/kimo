#!/usr/bin/env python3
"""Exact native matched-clock moving plate insert, actual CC0 stock + SDK EXRs.

Four distinct F32 working-light textures, authored partial alpha/signed HDR.
Native sealed host tracking, exact 24000/1001 host↔insert clock, hard/soft
spatial reconstruction against independently clipped direct-UV oracles.
"""
import argparse
import copy
import json
import os
import shutil
import sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR as exr
from PIL import Image,ImageDraw,ImageFont
import tracked_plate_insert_stock_proof as plates
from tracked_plate_insert_bilinear_stock_proof import independent_frame
from tracked_plate_insert_soft_stock_proof import oracle,PROFILE,TW,TH
from multi_plane_roto_stock_proof import W,H,STRICT,render,display
from planar_donor_stock_proof import ffmpeg,sha,hash_bytes
from verified_lens_stock_proof import read_rgba

FIRST=101
RATE=(24000,1001)
FPS=RATE[0]/RATE[1]
CHROMA=(.64,.33,.30,.60,.15,.06,.3127,.3290)


def setup(c,source,count):
    c("new_project",width=W,height=H,fps=FPS)
    c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False,"reference_white":100.})
    a=c("import_media",path=str(source))["asset_id"];tr=c("add_track")["track_id"]
    return c("add_clip",track_id=tr,asset_id=a,source_type="media",start=0,duration=count/FPS,fit="stretch")["clip_id"]


def prepare_host(stock,out):
    original,masks,_,_,evidence=plates.prepare(stock,out)
    raw=ffmpeg(["-threads","1","-i",original,"-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
    host=out/"exact-ntsc-host.mkv"
    ffmpeg(["-f","rawvideo","-pix_fmt","rgb48le","-s",f"{W}x{H}","-r","24000/1001","-i","pipe:0","-frames:v","4","-an","-c:v","ffv1","-level","3","-slicecrc","1","-pix_fmt","gbrp16le","-threads","1","-n",host],raw)
    assert ffmpeg(["-threads","1","-i",host,"-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])==raw
    evidence.update({"exact_ntsc_host_sha256":sha(host),"rate":{"num":RATE[0],"den":RATE[1]},
                     "source_native_rgb16_sha256":hash_bytes(raw)})
    return host,masks,evidence


def sdk_write(path,texture,frame,white=100.,tag="straight"):
    attrs={"type":exr.scanlineimage,"compression":exr.NO_COMPRESSION,"chromaticities":CHROMA,
           "whiteLuminance":float(white),"colorInteropID":"lin_rec709_scene",
           "kimoAlphaMode":tag,"kimoPlateFrame":int(frame),
           "kimoPlateRateNum":RATE[0],"kimoPlateRateDen":RATE[1]}
    with exr.File(attrs,{k:np.ascontiguousarray(texture[:,:,i]) for i,k in enumerate("RGBA")}) as f:
        f.write(str(path))


def sdk_read(path):
    with exr.File(str(path),separate_channels=True) as f:
        h=dict(f.header())
        assert f.channels()["R"].pixels.dtype==np.float32
        a=np.stack([f.channels()[k].pixels for k in "RGBA"],axis=-1)
        return a,h


def author_sequence(stock,directory):
    directory.mkdir()
    rows=[];tex=[]
    y,x=np.mgrid[:TH,:TW]
    for i in range(4):
        time=[.5,1.5,2.5,3.5][i]
        raw=ffmpeg(["-threads","1","-ss",time,"-i",stock/"speedboat.webm","-vf",f"scale={TW}:{TH}:force_original_aspect_ratio=increase:flags=lanczos,crop={TW}:{TH}",
                    "-frames:v","1","-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
        rgb=np.frombuffer(raw,"<u2").reshape(TH,TW,3).astype(np.float64)/65535.
        rgb=np.where(rgb<.081,rgb/4.5,((rgb+.099)/1.099)**(1/.45))
        rgb*=1.+i*.28
        alpha=np.clip(.32+.68*x/(TW-1)+.11*np.sin(y*.06+i),0,1).astype(np.float32)
        alpha[(x<3)&(y>=12)&(y<36)]=0.
        # A different deliberately reviewed moving HDR/signed design on
        # each real-stock texture. Zero-alpha hidden RGB must not leak.
        rgb[(y>=TH//3+i*8)&(y<TH//3+i*8+5),0]=1.65+i*.2
        rgb[(x>7+i*3)&(x<10+i*3)&(y>86)&(y<126),2]=-.22-i*.08
        rgb[alpha==0]=[200.,-170.,150.]
        img=np.dstack([rgb,alpha]).astype(np.float32)
        number=FIRST+i;path=directory/f"frame_{number:08d}.exr";sdk_write(path,img,number)
        decoded,h=sdk_read(path)
        assert np.array_equal(img.view("u4"),decoded.view("u4")) and h["kimoPlateFrame"]==number
        assert h["kimoPlateRateNum"]==RATE[0] and h["kimoPlateRateDen"]==RATE[1] and h["whiteLuminance"]==100.
        assert np.min(decoded[:,:,:3])<0 and np.max(decoded[:,:,:3])>1 and np.any(decoded[:,:,3]<1)
        tex.append(decoded)
        rows.append(dict(frame=number,file=path.name,bytes=path.stat().st_size,sha256=sha(path)))
    assert len({hash_bytes(t.astype("<f4").tobytes()) for t in tex})==4
    manifest={"schema":"kimo.verified-exr-sequence.1","width":TW,"height":TH,
              "first_frame":FIRST,"rate":{"num":RATE[0],"den":RATE[1]},"transfer":"scene_linear",
              "gamut":0,"reference_white_nits":100.,"alpha":"straight","storage":"float32","frames":rows}
    path=directory/"manifest.json";path.write_text(json.dumps(manifest,indent=2)+"\n")
    return path,tex,manifest


def one_frame(c,dest,i):
    r=c("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=i,frame_count=1,alpha_mode="associated")
    m=dest/"manifest.json";assert r["manifest_sha256"]==sha(m)
    row=json.loads(m.read_text())["frames"][0];assert row["frame"]==i and sha(dest/row["file"])==row["sha256"]
    return read_rgba(dest/row["file"])


def run(binary,stock,out):
    host,masks,evidence=prepare_host(stock,out)
    manifest,textures,doc=author_sequence(stock,out/"reviewed-moving-texture")
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    refusals={};proof_rows=[];hashes=[hash_bytes(t.astype("<f4").tobytes()) for t in textures]
    tool="apply_track_fit_plate_insert"
    with Kimo(exe=str(binary),timeout=240) as k:
        c=k.call
        # Deliberately exact NTSC source clock; tracking itself stays the
        # established measured immutable independent-plane route.
        old_setup=plates.setup;plates.setup=setup
        try: clip,asset,sealed,fits,known,planes=plates.track(c,host,masks)
        finally:plates.setup=old_setup
        host_native=render(c,out/"host-native")
        request={"target_clip_id":clip,"expect_source_sha256":sha(host),"planes":planes,"screen_id":"screen",
                 "texture_path":str(manifest),"expect_texture_sha256":sha(manifest),"texture_width":TW,
                 "texture_height":TH,"texture_working_gamut":0,"texture_filter":"projected_bilinear_integral",
                 "texture_sequence":{"first_frame":FIRST,"rate_num":RATE[0],"rate_den":RATE[1]},
                 "min_heldout":6,"max_heldout_p95_px":STRICT,"include_rows":True}
        def reject(name,needle,command,args):
            before=c("get_project")
            try:c(command,**args)
            except KimoError as err:
                assert needle in str(err),(name,str(err))
                assert before==c("get_project"),name
                refusals[name]=str(err)
            else:raise AssertionError(name)
        # Admit and render the actual moving insert in hard visibility mode.
        before=c("get_project");hard_plan=c(tool,**request)
        assert before==c("get_project") and hard_plan["ready"]
        assert c(tool,**dict(request,dry_run=False,expect_revision=hard_plan["revision"],expect_plan_sha256=hard_plan["plan_sha256"]))["applied"]
        hard=render(c,out/"hard-native");c("undo")
        request["soft_holdouts"]=PROFILE
        reject("wrong manifest SHA","manifest SHA",tool,dict(request,expect_texture_sha256="0"*64))
        reject("wrong rational rate","exact matched rational clock",tool,dict(request,texture_sequence={"first_frame":FIRST,"rate_num":24,"rate_den":1}))
        reject("wrong first insert frame","extent or exact rational clock mismatch",tool,dict(request,texture_sequence=dict(request["texture_sequence"],first_frame=FIRST+1)))
        reject("unexpected sequence parameter","unknown field",tool,dict(request,texture_sequence=dict(request["texture_sequence"],loop=True)))
        reject("wrong texture dimensions","manifest raster",tool,dict(request,texture_width=TW+1))
        # Author a second independently hashed but incompatible manifest.
        bad_dir=out/"wrong-white";shutil.copytree(manifest.parent,bad_dir)
        bad_doc=copy.deepcopy(doc);bad_doc["reference_white_nits"]=120.
        badpath=bad_dir/manifest.name;badpath.write_text(json.dumps(bad_doc))
        reject("wrong white","working color",tool,dict(request,texture_path=str(badpath),expect_texture_sha256=sha(badpath)))
        short_dir=out/"wrong-count";shutil.copytree(manifest.parent,short_dir)
        short=copy.deepcopy(doc);short["frames"]=short["frames"][:3]
        short_path=short_dir/manifest.name;short_path.write_text(json.dumps(short))
        reject("wrong sequence count","extent",tool,dict(request,texture_path=str(short_path),expect_texture_sha256=sha(short_path)))
        plan=c(tool,**request)
        assert plan["ready"] and plan["texture_manifest_sha256"]==sha(manifest)
        assert plan["temporal_profile"]=="exact_reviewed_host_frame_to_insert_frame_1to1"
        assert [r["insert_frame"] for r in plan["area_rows"]]==list(range(FIRST,FIRST+4))
        assert [r["insert_straight_rgba_f32le_sha256"] for r in plan["area_rows"]]==hashes
        assert len(plan["insert_member_paths"])==4
        altered=copy.deepcopy(request);altered["soft_holdouts"][0]["edges"][0]["inner_px"]+=.5
        reject("stale reviewed geometry","plan_drift",tool,dict(altered,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]))
        assert c(tool,**dict(request,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]))["applied"]
        soft=render(c,out/"soft-native")
        for j,i in enumerate([3,0,2,1,3,0]):
            assert np.array_equal(one_frame(c,out/f"seek-{j:02}",i).view("u4"),soft[i].view("u4"))
        c("undo");assert np.array_equal(render(c,out/"undo-native").view("u4"),host_native.view("u4"))
        c("redo");assert np.array_equal(render(c,out/"redo-native").view("u4"),soft.view("u4"))
        # Replacing the same graph via generic tools may not change the
        # reviewed manifest identity or frame clock.
        original_project=out/"moving.kimo";c("save_project",path=str(original_project))
        meta=json.loads(original_project.read_text());assert meta["kimo"]["schema_version"]==28
        effect=meta["tracks"][0]["clips"][0]["effects"][0]
        graph=json.loads(effect["strings"]["graph"]);graph["nodes"][0]["params"]["insert"]["texture_sha256"]="0"*64
        reject("generic edit texture swap","identity change", "add_vfx_graph",dict(clip_id=clip,effect_id=effect["id"],graph=graph,mix=1.,fade=0.))
        broken=copy.deepcopy(meta);broken["kimo"]["schema_version"]=27;bad=out/"downgraded.kimo";bad.write_text(json.dumps(broken))
        reject("schema downgrade","schema_version 28","load_project",{"path":str(bad)})
        # Move all files as one package, explicitly update all registered
        # effect dependencies; original picture is verified-relinked too.
        relocation=out/"relocated";relocation.mkdir();newhost=relocation/host.name;shutil.copyfile(host,newhost)
        newtex=relocation/"insert-package";shutil.copytree(manifest.parent,newtex)
        rel=c("plan_verified_media_relink",paths={asset:str(newhost)})
        c("apply_verified_media_relink",paths={asset:str(newhost)},plan_id=rel["plan_id"])
        project=relocation/"project.kimo";c("save_project",path=str(project))
        p=json.loads(project.read_text());s=p["tracks"][0]["clips"][0]["effects"][0]["strings"]
        for key,v in list(s.items()):
            if key=="aux_path" or key.startswith("insert_member_"):
                s[key]=str(Path("insert-package")/Path(v).name)
        project.write_text(json.dumps(p,indent=2))
    with Kimo(exe=str(binary),timeout=240) as k:
        c=k.call;c("load_project",path=str(project));assert c("verify_original_media")["verified"]==1
        deps=c("list_dependencies",check_hash=True)["items"]
        selected=[r for r in deps if ".strings.insert_member_" in r["field"] or r["field"].endswith(".strings.aux_path")]
        assert len(selected)==5
        for dep in selected:
            p=Path(dep["resolved"])
            assert p.parent==newtex and sha(p)==sha(manifest.parent/p.name)
        assert np.array_equal(render(c,out/"relocated-native").view("u4"),soft.view("u4"))
        target=newtex/f"frame_{FIRST+2:08d}.exr";data=target.read_bytes();st=target.stat()
        decoy=textures[2].copy();decoy[20,24,0]+=.125;sdk_write(target,decoy,FIRST+2)
        assert target.stat().st_size==st.st_size and not np.array_equal(sdk_read(target)[0].view("u4"),textures[2].view("u4"))
        os.utime(target,ns=(st.st_atime_ns,st.st_mtime_ns))
        assert target.stat().st_mtime_ns==st.st_mtime_ns
        def fail_export(name,needle,frame=2):
            destination=out/name
            try:c("export_scene_linear_exr_sequence",dest_dir=str(destination),start_frame=frame,frame_count=1,alpha_mode="associated")
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert not destination.exists()
                refusals[name]=str(e)
            else:raise AssertionError(name+" published")
        try:fail_export("same_stat_valid_decoy","reviewed SHA256")
        finally:target.write_bytes(data);os.utime(target,ns=(st.st_atime_ns,st.st_mtime_ns))
        renamed=target.with_suffix(".withheld")
        target.rename(renamed)
        try:fail_export("missing_member","No such file")
        finally:renamed.rename(target)
        assert np.array_equal(one_frame(c,out/"restored-native",2).view("u4"),soft[2].view("u4"))
    stats={"hard_bitwise_words":0,"soft_bitwise_words":0,"hard_max_error":0.,"soft_max_error":0.,"refusals":len(refusals)}
    for i in range(4):
        sh,oh=[np.asarray(known[n]["H"][i]) for n in ("screen","occluder")]
        expected,a,cov,*_=independent_frame(host_native[i],textures[i],sh,oh)
        ref,tr,alpha,convergence,_=oracle(host_native[i],textures[i],sh,oh)
        hard_error=float(np.abs(hard[i].astype(np.float64)-expected).max())
        soft_error=float(np.abs(soft[i].astype(np.float64)-ref).max())
        protected=tr==0
        assert hard_error<2e-6 and soft_error<2e-6
        assert np.array_equal(soft[i][protected].view("u4"),host_native[i][protected].view("u4"))
        assert abs(plan["area_rows"][i]["integrated_holdout_transmission_area"]-tr.sum())<2e-7
        assert abs(plan["area_rows"][i]["integrated_insert_alpha"]-alpha.sum())<2e-7
        hm=int((hard[i].view("u4")==expected.view("u4")).sum())
        sm=int((soft[i].view("u4")==ref.view("u4")).sum())
        stats["hard_bitwise_words"]+=hm;stats["soft_bitwise_words"]+=sm
        stats["hard_max_error"]=max(stats["hard_max_error"],hard_error);stats["soft_max_error"]=max(stats["soft_max_error"],soft_error)
        proof_rows.append(dict(host_frame=i,insert_frame=FIRST+i,hard_error=hard_error,soft_error=soft_error,
                               hard_matching_words=hm,soft_matching_words=sm,protected_pixels=int(protected.sum()),
                               refined_quadrature_error=convergence))
        print(proof_rows[-1],flush=True)
    im=Image.new("RGB",(1010,895),"#101d27");d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=23);body=ImageFont.load_default(size=14)
    d.text((16,10),"KIMO  /  Frame-exact moving screen replacement",font=title,fill="#e9f3f7")
    d.text((16,40),"Native sealed stock host: 24000/1001 fps; exact reviewed FLOAT32 texture source frames 101-104.",font=body,fill="#b8d8df")
    for i in range(4):
        y=83+i*197
        fill=textures[i].copy();fill[:,:,:3]=fill[:,:,:3]*fill[:,:,3,None]+.14*(1-fill[:,:,3,None]);fill[:,:,3]=1.
        for j,(name,p) in enumerate([("Reviewed fill over gray",display(fill).resize((320,180),Image.Resampling.NEAREST)),("Hard holdout (native)",display(hard[i])),("Soft holdout (native)",display(soft[i]))]):
            x=16+332*j;d.text((x,y-17),f"{i} -> {FIRST+i}  |  {name}",font=body,fill="#dbeef4");im.paste(p,(x,y))
    d.text((16,875),f"All native reference frames verified. Soft max FLOAT32 error {stats['soft_max_error']:.2g}. Display-only clamping; signed/HDR untouched in EXRs.",font=body,fill="#b8d8df")
    im.save(out/"comparison.png")
    evidence.update({"binary_sha256":sha(binary),"manifest_sha256":sha(manifest),"texture_hashes":hashes,"source_measurement":sealed,
                     "fits":fits,"known":known,"hard_plan":hard_plan,"soft_plan":plan,"rows":proof_rows,"stats":stats,"refusals":refusals,
                     "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}})
    (out/"proof.json").write_text(json.dumps(evidence,indent=2)+"\n")
    print(json.dumps(stats,indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for arg in ["binary","stock","out"]:p.add_argument(arg,type=Path)
    a=p.parse_args();run(a.binary.resolve(),a.stock.resolve(),a.out.resolve())

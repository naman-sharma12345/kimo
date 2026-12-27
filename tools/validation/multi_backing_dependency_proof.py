#!/usr/bin/env python3
"""Actual MCP role dependency/track matte/effect mask guard proof.

Reuses the independently authored real-stock W24 fixture, rather than
asserting only on synthetic graph descriptors. Refusals must leave the entire
serialized native project unchanged, and valid downstream compositing remains
available. No originals or reviewed fixture files are modified.
"""
import argparse,hashlib,json,os,sys
from pathlib import Path
import numpy as np
from multi_backing_stock_proof import W,H,sha,cfg,media,roles_paths,graph,read_rgba


def project_sha(c):
    return hashlib.sha256(json.dumps(c("get_project"),sort_keys=True,separators=(",",":"),ensure_ascii=False).encode()).hexdigest()


def render(c,out):
    r=c("export_scene_linear_exr_sequence",dest_dir=str(out),start_frame=0,frame_count=1,alpha_mode="associated")
    manifest=out/"manifest.json";assert sha(manifest)==r["manifest_sha256"]
    entry=json.loads(manifest.read_text())["frames"][0];p=out/entry["file"];assert sha(p)==entry["sha256"]
    return read_rgba(p)


def run(binary,stock_proof,out):
    evidence=json.loads((stock_proof/"proof.json").read_text());assert sha(binary)==evidence["binary_sha256"]
    paths=roles_paths(stock_proof,"scalar","composite")
    originals={str(p.relative_to(stock_proof)):sha(p) for p in paths.values()}
    assert all(evidence["files_sha256"][n]==h for n,h in originals.items())
    out.mkdir(parents=True,exist_ok=False)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off";refusals={}
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;cfg(c);clips={r:media(c,p) for r,p in paths.items()};t=c("add_track")["track_id"]
        host=c("add_clip",track_id=t,source_type="solid",color=[0,0,0],start=0,duration=1)["clip_id"]
        g=graph(clips,"scalar","composite");attach={"clip_id":host,"graph":g,"clip_inputs":clips,"hide_inputs":True}
        def reject(label,needle,tool,**args):
            before=project_sha(c)
            try:c(tool,**args)
            except KimoError as e:
                assert needle in str(e),(label,str(e));after=project_sha(c);assert before==after,label
                refusals[label]={"error":str(e),"unchanged_project_sha256":before}
            else:raise AssertionError(label)
        c("set_track_matte",clip_id=clips["backing0"],matte_clip_id=clips["target"],mode="alpha_inverted")
        reject("already_track_matted_input","track-matted","add_vfx_graph",**attach)
        c("remove_track_matte",clip_id=clips["backing0"])
        effect=c("add_vfx_graph",**attach)["effect_id"]
        baseline=render(c,out/"valid-baseline")
        assert np.array_equal(baseline.view(np.uint32),read_rgba(stock_proof/"scalar-composite/frame_00000000.exr").view(np.uint32))
        reject("new_track_matted_role","track-matted","set_track_matte",clip_id=clips["heldout_capture"],matte_clip_id=clips["target"],mode="alpha")
        reject("heldout_directly_reads_training","transitive training/heldout dependency","add_set_channels",clip_id=clips["heldout_capture"],ref_clip_id=clips["capture0"],r_source="ref",r_channel="red")
        reject("training_directly_reads_heldout","transitive training/heldout dependency","add_set_channels",clip_id=clips["capture0"],ref_clip_id=clips["heldout_capture"],r_source="ref",r_channel="red")
        t=c("add_track")["track_id"];bridge=c("add_clip",track_id=t,source_type="solid",color=[.1,.2,.3],start=0,duration=1)["clip_id"]
        bridge_effect=c("add_set_channels",clip_id=clips["capture0"],ref_clip_id=bridge,r_source="ref",r_channel="red")["effect_id"]
        reject("training_reads_heldout_through_bridge","transitive training/heldout dependency","add_set_channels",clip_id=bridge,ref_clip_id=clips["heldout_capture"],r_source="ref",r_channel="red")
        c("remove_effect",clip_id=clips["capture0"],effect_id=bridge_effect);c("delete_clip",clip_id=bridge)
        m=c("add_mask",clip_id=host,kind="rect",mode="none",params={"cx":.5,"cy":.5,"w":.5,"h":.5})["mask_id"]
        reject("effect_level_output_blend_mask","effect-level mask_layer","set_effect_mask",clip_id=host,effect_id=effect,mask_id=m)
        c("remove_mask_layer",clip_id=host,mask_id=m)
        final=render(c,out/"valid-after-refusals");assert np.array_equal(baseline.view(np.uint32),final.view(np.uint32))
        # An explicitly authored downstream graph compositing node, in
        # contrast to a host effect mask, is permitted and produces expected
        # Porter-Duff output from the validated independently extracted P/A.
        cut_clips={r:id for r,id in clips.items() if r!="target"};g2=graph(cut_clips,"scalar","cutout")
        g2["nodes"].extend([{"id":"new_solid","type":"solid","params":{"color":[.25,.5,.75,1.]}},{"id":"over","type":"alpha_composite","inputs":{"source":"extract","backdrop":"new_solid"},"params":{"op":"source_over"}}]);g2["output"]="over"
        c("add_vfx_graph",clip_id=host,effect_id=effect,graph=g2,clip_inputs=cut_clips,hide_inputs=True)
        downstream=render(c,out/"valid-downstream-over")
    with np.load(stock_proof/"independent-truth.npz") as truth:
        p=truth["scalar-cutout"];a=truth["alpha"]
        expected=p.copy();expected[:,:,:3]=p[:,:,:3].astype(np.float64)+(1-a.astype(np.float64))[:,:,None]*np.array([.25,.5,.75]);expected[:,:,3]=1.
    err=float(np.max(np.abs(downstream.astype(np.float64)-expected)));assert err<2e-6,err
    assert originals=={str(p.relative_to(stock_proof)):sha(p) for p in paths.values()}
    report={"binary_sha256":sha(binary),"fixture_proof_sha256":sha(stock_proof/"proof.json"),"fixture_originals_unchanged":True,"valid_source_composite_before_after_bit_identical":True,"valid_downstream_native_full_rgba_pixels":W*H,"valid_downstream_max_rgba_error":err,"refusals":refusals,"files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps(report,indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("stock_proof",type=Path);a.add_argument("out",type=Path);p=a.parse_args();run(p.binary.resolve(),p.stock_proof.resolve(),p.out.resolve())

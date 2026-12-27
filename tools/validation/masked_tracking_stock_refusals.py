#!/usr/bin/env python3
"""Actual refusal subproof on the prepared CC0 hidden-variant fixture."""
from pathlib import Path
import argparse,copy,json,sys
from masked_tracking_stock_proof import ROI,FPS,W,H,setup,sha


def run(binary,out):
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    prepared=json.loads((out/"prepared.json").read_text());source=out/"variant-a.mkv"
    assert sha(source)==prepared["variant_sha256"][0]
    # Use the same original mask bytes as the passed metamorphic proof.
    masks=copy.deepcopy(prepared["masks"])
    for m in masks:
        p=out/f"visibility-{m['frame']}.kimopx"
        assert sha(p)==m["visibility"]["sha256"]
        m["visibility"]["path"]=str(p)
    refused={}
    with Kimo(exe=str(binary),timeout=120) as k:
        c=k.call;clip=setup(c,source,4)
        req=dict(clip_id=clip,expect_source_sha256=sha(source),start=0,end=3,roi=ROI,masks=masks,
            max_features=200,min_distance=4,window=5,levels=2,fb_threshold_px=.12,holdout_every=4,
            min_train=12,min_heldout=6,min_train_hull_fraction=.10,min_heldout_hull_fraction=.05,max_heldout_p95_px=.25)
        def reject(name,tool,needle,**args):
            try:c(tool,**args)
            except KimoError as e:
                s=str(e);assert needle in s,(name,s)
                refused[name]={"tool":tool,"message":s}
            else:raise AssertionError(f"{name} incorrectly accepted")
        t=c("track_features_masked",**req);assert t["visibility"]["ready_for_fit"]
        f=c("fit_track_homography",track_id=t["track_id"],corners=ROI,smooth=0,f_scale_px=.05,ransac_threshold_px=.10)
        reject("no_carried_masked_fit","fit_track_homography","cannot carry",track_id=t["track_id"],corners=ROI,sparse_frames="carry")
        reject("no_unmasked_ECC","ecc_refine_track","unmasked ECC",fit_id=f["fit_id"])
        reject("no_unmasked_direct_LK","lk_residual_audit","unmasked direct-anchor LK",fit_id=f["fit_id"])
        strict=dict(req,min_train_hull_fraction=.99)
        inadmissible=c("track_features_masked",**strict)
        assert not inadmissible["visibility"]["ready_for_fit"]
        reject("insufficient_reference_hull","fit_track_homography","convex-hull coverage",track_id=inadmissible["track_id"],corners=ROI)
        bad=copy.deepcopy(req);bad["masks"][1]["visibility"]["sha256"]="0"*64
        reject("incorrect_reviewed_mask_hash","track_features_masked","SHA256",**bad)
        bad=copy.deepcopy(req);bad["masks"][1]["frame"]=0
        reject("nonconsecutive_mask_binding","track_features_masked","consecutive",**bad)
    assert sha(source)==prepared["variant_sha256"][0]
    for m in masks:assert sha(Path(m["visibility"]["path"]))==m["visibility"]["sha256"]
    report={"binary_sha256":sha(binary),"refusals":refused,
        "deliberate_minimum_train_hull_fraction":.99,"insufficient_coverage_rows":inadmissible["visibility"]["rows"],
        "original_source_and_masks_unchanged":True}
    (out/"refusals.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("proof_directory",type=Path);a=p.parse_args()
    run(a.binary.resolve(),a.proof_directory.resolve())

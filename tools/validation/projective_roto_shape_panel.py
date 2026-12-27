#!/usr/bin/env python3
"""Display-only magnified shape-key panel from existing native EXRs.

Independently compare actual animated shape masks to a dense *fixed-shape*
oracle under the same measured plane. This distinguishes actual authored
shape refinement from motion of the plane. No new native render or altered
source pixels.
"""
import argparse, hashlib, json
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
import projective_roto_stock_proof as p
from roto_feather_oracle import selected_cells,pixel_oracle


def run(out):
    proof=json.loads((out/"proof.json").read_text())
    h=json.loads((out/"fit-and-plan.json").read_text())["H"]
    assert proof["shape_keys"] and proof["feather"]=={"inner_px":3.,"outer_px":4.,"samples_per_axis":16}
    primary=p.points(); extras=p.extra_contours()
    refined=p.artist_refinement(primary,"outer")
    refined_extras=[p.artist_refinement(c["points"],c["role"]) for c in extras]
    metrics={}
    for d in h["frames_data"]:
        f=d["rel_frame"];u=min(1.,f/5)
        base=[p.projected_dense(v,d["H_px"]) for v in [primary]+[q["points"] for q in extras]]
        animated=[p.projected_dense(v,d["H_px"]) for v in [p.lerp_shape(primary,refined,u)]+[p.lerp_shape(q["points"],q2,u) for q,q2 in zip(extras,refined_extras)]]
        cells=selected_cells(animated,p.W,p.H)
        truth=pixel_oracle(base,cells)
        actual=p.read_exr(out/f"matte-{f}.exr")[:,:,0]
        delta=np.abs(np.array([actual[y,x] for x,y in cells])-truth)
        metrics[str(f)]={"correction_fraction_of_key":u,"max_delta_vs_fixed_shape_dense_oracle":float(delta.max()),"selected_cells_delta_ge_0p02":int((delta>=.02).sum())}
    assert all(metrics[str(f)]["selected_cells_delta_ge_0p02"]>0 for f in (3,6)),metrics
    print(json.dumps(metrics,indent=2))
    bg=(12,18,27);ink=(232,240,246);muted=(151,173,194);accent=(130,217,202)
    im=Image.new("RGB",(1264,700),bg);d=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=26);sub=ImageFont.load_default(size=17);sm=ImageFont.load_default(size=15)
    d.text((24,12),"KIMO / Animated artist shape refinement over measured planar track",font=title,fill=ink)
    d.text((26,48),"Real CC0 speedboat plate. Native renderer: 3 px inward / 4 px outward feather. Three authored-time samples.",font=sub,fill=muted)
    boxes=[("Actual source",20),("Native shape-key matte",435),("Native masked grade",850)]
    for label,x0 in boxes:d.text((x0,83),label,font=sub,fill=ink)
    def display(v,gray=False):
        if gray:v=np.repeat(v[:,:,None],3,axis=2)
        else:
            v=np.clip(v,0,1)
            v=np.where(v<=.0031308,12.92*v,1.055*np.power(v,1/2.4)-.055)
        return Image.fromarray(np.uint8(np.rint(np.clip(v,0,1)*255)))
    labels={0:"Frame 0 / authored base",3:"Frame 3 / 60% artist refinement",6:"Frame 6 / held final artist shape (key 5)"}
    for row,f in enumerate((0,3,6)):
        y0=118+row*188
        for (_,x0),name in zip(boxes,("source","matte","grade")):
            v=p.read_exr(out/f"{name}-{f}.exr")[:,:,:3]
            pic=display(v[:,:,0],True) if name=="matte" else display(v)
            im.paste(pic.crop((75,24,279,90)).resize((408,132),Image.Resampling.LANCZOS),(x0,y0))
        d.text((20,y0+135),labels[f],font=sub,fill=accent)
        err=proof["frames"][str(f)]["matte_max_abs_error_vs_dense_fit"]
        d.text((435,y0+137),f"Max independent alpha error: {err:.5g}",font=sm,fill=muted)
        d.text((435,y0+157),f"{metrics[str(f)]['selected_cells_delta_ge_0p02']} sampled cells differ >=.02 vs fixed shape",font=sm,fill=muted)
        d.text((850,y0+137),f"Exterior unchanged: {proof['frames'][str(f)]['outside_mask_unchanged_pixels']:,} pixels",font=sm,fill=muted)
    panel=out/"shape-keys-comparison.png";im.save(panel)
    (out/"shape-key-delta-proof.json").write_text(json.dumps({"native_binary":proof["binary"],"method":"independent sampled dense projection/distance of unchanged base vs actual animated native matte","metrics":metrics,"panel_sha256":hashlib.sha256(panel.read_bytes()).hexdigest()},indent=2)+"\n")


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("proof_directory",type=Path);q=a.parse_args();run(q.proof_directory.resolve())

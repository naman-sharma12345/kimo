#!/usr/bin/env python3
"""Actual sealed CC0 plate insert with asymmetric projected smooth holdouts.

Compare complete native working-light EXRs and the hard-edge control.
Independent reference constructs the affine ownership atlas globally,
then clips patches and pixels; direct UV and minimum signed distances
are evaluated at symmetric cubature points, not engine Duffy rules.
Authored edges on controlled real stock are not recovered captured alpha.
"""
import argparse
import copy
import json
import os
import sys
from pathlib import Path

os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from tracked_plate_insert_bilinear_stock_proof import TW, TH, axis, BARY, QW, make_low_tex
from tracked_plate_insert_stock_proof import (
    prepare, track, write_texture, homography, clip_axis, clip_poly, area, SCREEN, OCC,
)
from multi_plane_roto_stock_proof import W, H, STRICT, apply_h, render, display
from planar_donor_stock_proof import sha

WIDTHS = np.array([[2.5, 7.25], [5.75, 1.25], [11., 4.5], [3., 9.75]], np.float64)
PROFILE = [{"role_id": "occluder", "edges": [
    {"inner_px": float(i), "outer_px": float(o)} for i, o in WIDTHS]}]


def linear_clip(poly, g):
    """Intersect a CCW polygon with g0*x+g1*y+g2>=0."""
    if not poly:
        return []
    a = poly[-1]
    def value(p):
        return g[0]*p[0]+g[1]*p[1]+g[2]
    da = value(a)
    out = []
    for b in poly:
        db = value(b)
        if (da < 0) != (db < 0):
            f = da/(da-db)
            out.append((a[0]+f*(b[0]-a[0]), a[1]+f*(b[1]-a[1])))
        if db >= 0:
            out.append(b)
        a, da = b, db
    return out


def atlas(occ):
    delta = np.roll(occ, -1, axis=0)-occ
    normals = np.stack((-delta[:, 1], delta[:, 0]), axis=1)
    normals /= np.linalg.norm(normals, axis=1)[:, None]
    gs = np.c_[normals, WIDTHS[:, 1]-np.sum(normals*occ, axis=1)] / WIDTHS.sum(axis=1)[:, None]
    regions = []
    all_area = 0.
    for i, g in enumerate(gs):
        owner = [(0., 0.), (float(W), 0.), (float(W), float(H)), (0., float(H))]
        for j, other in enumerate(gs):
            if j != i:
                owner = linear_clip(owner, other-g)
        clear = linear_clip(owner, -g)
        ramp = linear_clip(linear_clip(owner, g), np.array([0., 0., 1.])-g)
        opaque = linear_clip(owner, g-np.array([0., 0., 1.]))
        all_area += sum(map(area, [clear, ramp, opaque]))
        for region in [clear, ramp]:
            if area(region) > 0:
                regions.append(region)
    assert abs(all_area-W*H) < 1e-7, all_area
    return gs, regions


def proof_texture(tex):
    tex = make_low_tex(tex)
    # Explicit partial alpha, and a thin luminous stripe through the screen.
    # These are authored texture values rather than decoded/implied coverage.
    y, x = np.mgrid[:TH, :TW]
    tex[:, :, 3] = (.53+.47*x/(TW-1)).astype(np.float32)
    tex[(y >= TH//3) & (y < TH//3+2), 0] = 1.8
    return tex


def oracle(host, tex, screen_h, hold_h, hard=None):
    forward = screen_h @ homography([[0, 0], [1, 0], [1, 1], [0, 1]], SCREEN)
    inv = np.linalg.inv(forward)
    xx, yy = np.meshgrid(axis(TW), axis(TH))
    grid = apply_h(forward, np.stack([xx.ravel(), yy.ravel()], axis=1)).reshape(TH+2, TW+2, 2)
    occ = apply_h(hold_h, OCC)
    gs, regions = atlas(occ)
    if hard is not None:
        # Partition each global soft-transmitting atlas segment into the
        # exterior of the known crisp convex foreground. No raster masks.
        admitted=[]
        for region in regions:
            remainder=region
            for a,b in zip(hard,np.roll(hard,-1,axis=0)):
                dx,dy=b-a
                line=np.array([-dy,dx,dy*a[0]-dx*a[1]])
                ex=linear_clip(remainder,-line)
                if area(ex)>0:admitted.append(ex)
                remainder=linear_clip(remainder,line)
        regions=admitted
    assoc = tex.astype(np.float64)
    assoc[:, :, :3] *= assoc[:, :, 3, None]
    triangle_list, pixel_list = [], []
    for y in range(TH+1):
        for x in range(TW+1):
            q = [tuple(grid[y, x]), tuple(grid[y, x+1]), tuple(grid[y+1, x+1]), tuple(grid[y+1, x])]
            for region in regions:
                patch = clip_poly(q, region)
                if area(patch) <= 0:
                    continue
                xlow = max(0, int(np.floor(min(p[0] for p in patch))))
                xhigh = min(W, int(np.ceil(max(p[0] for p in patch))))
                ylow = max(0, int(np.floor(min(p[1] for p in patch))))
                yhigh = min(H, int(np.ceil(max(p[1] for p in patch))))
                for j in range(ylow, yhigh):
                    strip = clip_axis(clip_axis(patch, 1, j, 1), 1, j+1, -1)
                    for i in range(xlow, xhigh):
                        cell = clip_axis(clip_axis(strip, 0, i, 1), 0, i+1, -1)
                        for k in range(1, len(cell)-1):
                            tri = (cell[0], cell[k], cell[k+1])
                            if area(tri) > 0:
                                triangle_list.append(tri)
                                pixel_list.append(j*W+i)
    ts, ids = np.asarray(triangle_list), np.asarray(pixel_list)
    def integrate(refine):
        accum = np.zeros((W*H, 5), np.float64)
        for start in range(0, len(ts), 2048):
            tr = ts[start:start+2048]
            index = ids[start:start+2048]
            if refine:
                a,b,c = tr[:,0],tr[:,1],tr[:,2]
                ab,bc,ca = (a+b)/2,(b+c)/2,(c+a)/2
                tr = np.concatenate([np.stack(t, axis=1) for t in
                                     [(a,ab,ca), (ab,b,bc), (ca,bc,c), (ab,bc,ca)]])
                index = np.tile(index,4)
            p = (BARY @ tr).reshape(-1, 2)
            # Direct continuous definition; no assumed region labels or
            # engine mask/color values enter the numerical reference.
            r = np.clip(np.min(p @ gs[:, :2].T + gs[:, 2], axis=1), 0, 1)
            t = (1-r)**2*(1+2*r)
            uv = np.clip(apply_h(inv, p)*[TW, TH]-.5, [0, 0], [TW-1, TH-1])
            a = uv.astype(np.int64)
            b = np.minimum(a+1, [TW-1, TH-1])
            u,v = (uv-a).T
            color = (assoc[a[:,1],a[:,0]]*((1-u)*(1-v))[:,None]
                     + assoc[a[:,1],b[:,0]]*(u*(1-v))[:,None]
                     + assoc[b[:,1],b[:,0]]*(u*v)[:,None]
                     + assoc[b[:,1],a[:,0]]*((1-u)*v)[:,None])
            z = np.c_[t[:,None]*color, t]
            d,e = tr[:,1]-tr[:,0],tr[:,2]-tr[:,0]
            ar = np.abs(d[:,0]*e[:,1]-d[:,1]*e[:,0])*.5
            vals = (z.reshape(-1,7,5)*QW[None,:,None]).sum(axis=1)*ar[:,None]
            np.add.at(accum, index, vals)
        return accum.reshape(H,W,5)
    rough, fine = integrate(False), integrate(True)
    delta = np.max(np.abs(rough-fine))
    assert delta < 7e-10, delta
    alpha = np.clip(fine[:,:,3],0,1)
    ba = (1-alpha)*host[:,:,3].astype(np.float64)
    oa = alpha+ba
    out = host.copy()
    touched = alpha > 0.
    out[touched,:3] = ((fine[:,:,:3]+ba[:,:,None]*host[:,:,:3])[touched]/oa[touched,None]).astype(np.float32)
    out[touched,3] = oa[touched].astype(np.float32)
    return out, fine[:,:,4], alpha, float(delta), occ


def plate_panel(out, hard, actual, frames, stats):
    canvas = Image.new("RGB", (1036, 572), "#121a22")
    d = ImageDraw.Draw(canvas)
    title = ImageFont.load_default(size=24)
    label = ImageFont.load_default(size=15)
    d.text((16,12), "KIMO  /  Tracked foreground edges", font=title, fill="#f2f5f8")
    d.text((16,46), "Same reviewed insert and two measured CC0 plates. Only the authored holdout changes.", font=label, fill="#b5c9d8")
    for j, frame in enumerate([0,3]):
        yy = 99+j*216
        tr, occ = frames[frame]
        for k, (name, p) in enumerate([("Hard edge (control)",display(hard[frame])),
                                      ("Soft edge (native)",display(actual[frame])),
                                      ("Edge detail / 3x crop, 8x color difference",display(8*np.abs(actual[frame]-hard[frame])))]):
            if k==2:
                cx,cy=np.mean(occ[[0,3]],axis=0)
                x=int(cx)-51;y=int(cy)-30
                p=p.crop((x,y,x+106,y+60)).resize((320,180),Image.Resampling.NEAREST)
            xx=16+338*k
            d.text((xx,yy-22),f"Frame {frame}  |  {name}",font=label,fill="#e0ebf2")
            canvas.paste(p,(xx,yy))
    d.text((16,522),f"Full-frame oracle: {stats['max_error']:.3g} max FLOAT RGBA error. At least {min(stats['unchanged_exterior']):,} protected pixels exact per frame.",font=label,fill="#a4e1cc")
    d.text((16,548),"Edges are authored in projected pixels. Not captured transparency, hidden-background reconstruction, or temporal blur.",font=label,fill="#b5c9d8")
    canvas.save(out/"comparison.png")


def run(binary, stock, out):
    path, masks, _, tex, evidence = prepare(stock,out)
    tex=proof_texture(tex)
    texture=out/"reviewed-soft-insert.kimopx"
    texture_hash=write_texture(texture,tex)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo,KimoError
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    refusals={}
    with Kimo(exe=str(binary),timeout=240) as k:
        c=k.call
        clip,asset,sealed,fits,known,planes=track(c,path,masks)
        sources=render(c,out/"original-native")
        req={"target_clip_id":clip,"expect_source_sha256":sha(path),"planes":planes,"screen_id":"screen",
             "texture_path":str(texture),"expect_texture_sha256":texture_hash,"texture_width":TW,
             "texture_height":TH,"texture_working_gamut":0,"texture_filter":"projected_bilinear_integral",
             "min_heldout":6,"max_heldout_p95_px":STRICT,"include_rows":True}
        tool="apply_track_fit_plate_insert"
        def reject(name,needle,command,args):
            before=c("get_project")
            try: c(command,**args)
            except KimoError as e:
                assert needle in str(e),(name,str(e));assert before==c("get_project")
                refusals[name]=str(e)
            else: raise AssertionError(name)
        def apply(request,plan):
            applied=c(tool,**dict(request,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]))
            assert applied["applied"]
        hard_plan=c(tool,**req);apply(req,hard_plan);hard=render(c,out/"hard-native")
        c("undo");assert np.array_equal(render(c,out/"undo-hard").view(np.uint32),sources.view(np.uint32))
        req["soft_holdouts"]=PROFILE
        for name, value, needle in [
            ("empty", [], "1..3"),
            ("duplicate",PROFILE*2,"unique occluder"),
            ("screen_role",[dict(PROFILE[0],role_id="screen")],"unique occluder"),
            ("unknown_role",[dict(PROFILE[0],role_id="mystery")],"unknown soft holdout"),
            ("missing_edge",[dict(PROFILE[0],edges=PROFILE[0]["edges"][:3])],"one width pair"),
            ("bad_width",[dict(PROFILE[0],edges=[{"inner_px":0,"outer_px":1}]*4)],"1/256"),
            ("unknown_edge_field",[dict(PROFILE[0],edges=[{"inner_px":1,"outer_px":2,"round":1}]*4)],"unknown field"),
        ]:reject(name,needle,tool,dict(req,soft_holdouts=value))
        reject("minification_filter","require projected_bilinear_integral",tool,dict(req,texture_filter="projected_texel_area_minify"))
        before=c("get_project");plan=c(tool,**req);assert c("get_project")==before
        assert plan["ready"] and plan["plan_sha256"]!=hard_plan["plan_sha256"]
        for row in plan["area_rows"]:
            assert row["visibility_profile"]=="projected_convex_miter_smoothstep_v1"
            assert "visible_geometric_area" not in row and row["max_relative_basis_quadrature_error_bound"]<1e-8
        altered=copy.deepcopy(req);altered["soft_holdouts"][0]["edges"][0]["outer_px"]+=.5
        reject("changed_width_after_review","plan_drift",tool,dict(altered,dry_run=False,expect_revision=plan["revision"],expect_plan_sha256=plan["plan_sha256"]))
        apply(req,plan);actual=render(c,out/"soft-native")
        c("undo");assert np.array_equal(render(c,out/"undo-soft").view(np.uint32),sources.view(np.uint32))
        c("redo");assert np.array_equal(render(c,out/"redo-soft").view(np.uint32),actual.view(np.uint32))
        project=out/"soft-insert.kimo";c("save_project",path=str(project))
        doc=json.loads(project.read_text());assert doc["kimo"]["schema_version"]==27
        doc["kimo"]["schema_version"]=26;bad=out/"downgraded.kimo";bad.write_text(json.dumps(doc))
        reject("schema_downgrade","schema_version 27","load_project",{"path":str(bad)})
    with Kimo(exe=str(binary),timeout=240) as k:
        k.call("load_project",path=str(project))
        assert np.array_equal(render(k.call,out/"reopened-native").view(np.uint32),actual.view(np.uint32))
    stats={"max_error":0.,"independent_refinement_max_error":0.,"frames":[],"unchanged_exterior":[],"bitwise_matching_rgba_words":0}
    frames=[]
    for i,row in enumerate(plan["area_rows"]):
        ref,tr,alpha,delta,occ=oracle(sources[i],tex,np.asarray(known["screen"]["H"][i]),np.asarray(known["occluder"]["H"][i]))
        err=float(np.max(np.abs(ref.astype(np.float64)-actual[i].astype(np.float64))))
        assert err<2e-6, (i,err)
        assert abs(row["integrated_holdout_transmission_area"]-tr.sum())<2e-7
        assert abs(row["integrated_insert_alpha"]-alpha.sum())<2e-7
        untouched=tr==0
        assert np.array_equal(actual[i][untouched].view(np.uint32),sources[i][untouched].view(np.uint32))
        changed=np.any(actual[i].view(np.uint32)!=hard[i].view(np.uint32),axis=2)
        assert changed.sum()>250
        stats["bitwise_matching_rgba_words"]+=int((actual[i].view(np.uint32)==ref.view(np.uint32)).sum())
        stats["max_error"]=max(err,stats["max_error"])
        stats["independent_refinement_max_error"]=max(delta,stats["independent_refinement_max_error"])
        stats["unchanged_exterior"].append(int(untouched.sum()))
        stats["frames"].append(dict(frame=i,hard_soft_changed_pixels=int(changed.sum()),transmission=float(tr.sum()),alpha=float(alpha.sum()),error=err))
        frames.append((tr,occ))
        print("verified stock soft holdout frame",i,stats["frames"][-1],flush=True)
    stats["native_words_verified"]=int(actual.size)
    stats["analytic_basis_bound"]=max(row["max_relative_basis_quadrature_error_bound"] for row in plan["area_rows"])
    plate_panel(out,hard,actual,frames,stats)
    proof={**evidence,"binary_sha256":sha(binary),"texture_sha256":texture_hash,"texture_shape":[TW,TH],
           "authored_soft_holdouts":PROFILE,"measurement":sealed,"known":known,"fits":fits,"plan":plan,
           "refusals":refusals,"stats":stats,"oracle":"Global affine ownership atlas, direct inverse UV and edge-distance minimum, symmetric degree-five quadrature plus independent 4-way refinement; all native EXR words.",
           "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(proof,indent=2)+"\n")
    print(json.dumps(stats,indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for arg in ["binary","stock","out"]:p.add_argument(arg,type=Path)
    args=p.parse_args();run(args.binary.resolve(),args.stock.resolve(),args.out.resolve())

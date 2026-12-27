#!/usr/bin/env python3
"""Controlled cleanup comparison on one real CC0 speedboat-derived frame.

prepare <verified-wave13-stock-directory> <new-proof-directory>: verified clean
reference, authored visible cable obstruction, real donor with declared
constant RGB mismatch and explicit registered region. No inferred hidden data.
run <actual-wave16-kimo-mcp> <prepared-proof-directory>: render actual
before, actual hard-paste baseline and actual native Poisson patch graph;
verify against independent analytic reference and absolute gradient residual.
"""
import argparse, hashlib, json, os, struct, sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
os.environ.setdefault("OMP_NUM_THREADS", "1")
import numpy as np
import OpenEXR

W, H = 320, 180
OFFSET = np.array([.0625, -.03125, .09375], dtype=np.float32)
PLATES = ("clean", "obstructed", "donor", "region")
HEAD = {"compression": OpenEXR.ZIP_COMPRESSION, "type": OpenEXR.scanlineimage}

def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

def read_exr(p):
    with OpenEXR.File(str(p), separate_channels=True) as f:
        a = np.stack([f.channels()[n].pixels for n in "RGBA"], axis=-1)
        assert a.shape == (H,W,4) and a.dtype == np.float32 and np.isfinite(a).all()
        return a

def rgba(rgb, alpha=1):
    a = np.broadcast_to(alpha,(H,W))
    return np.concatenate([np.broadcast_to(rgb,(H,W,3)), a[:,:,None]],axis=2).astype(np.float32)

def write(p, v):
    p.with_suffix(".kimopx").write_bytes(b"KIMOPX01" + struct.pack("<II",W,H) + v.astype("<f4").tobytes())
    OpenEXR.File(HEAD,{ch:v[:,:,i].copy() for i,ch in enumerate("RGBA")}).write(str(p.with_suffix(".exr")))

def prepared(stock, out):
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()): raise FileExistsError(out)
    src = stock/"clean.exr"
    prior = json.loads((stock/"proof.json").read_text())
    meta = json.loads((stock/"prepared.json").read_text())
    assert sha(src) == prior["file_sha256"]["clean.exr"]
    clean = read_exr(src).copy()
    assert np.all(clean[:,:,3] == 1)
    # Deliberately authored cable across the real sea, with independent
    # antialiased coverage. It is NOT in the original footage.
    y,x = np.indices((H,W),dtype=np.float64)
    vx,vy = 206.,51.
    u = np.clip(((x-52)*vx+(y-86)*vy)/(vx*vx+vy*vy),0,1)
    d = np.hypot(x-(52+vx*u),y-(86+vy*u))
    cable = np.clip(2.4-d,0,1)
    glint = np.clip(.9-np.abs(y-(84.2+vy*u)),0,1)*cable*.42
    cable_color = np.array([.065,.018,.009]) + glint[:,:,None]*np.array([.45,.28,.12])
    obstructed = rgba(clean[:,:,:3]*(1-cable[:,:,None])+cable[:,:,None]*cable_color)
    # Quantized donor = original clean reference + explicitly disclosed
    # constant working-linear RGB offset. No unknown clean pixels guessed.
    donor = rgba(clean[:,:,:3] + OFFSET)
    select = d <= 14.0
    assert np.all(select[cable>0]) and not select[[0,-1],:].any() and not select[:,[0,-1]].any()
    region = rgba(np.zeros(3), select)
    for name,v in zip(PLATES,[clean,obstructed,donor,region]): write(out/name,v)
    naive = np.where(select[:,:,None],donor,obstructed)
    # The exact analytic ideal (apart from FLOAT donor addition rounding)
    # is the clean image, since donor offset cancels from gradients and
    # the untouched target collar equals the true clean pixels.
    assert np.array_equal(obstructed[~select],clean[~select])
    fields={"scope":"controlled single real stock frame plus authored obstruction and known donor, not automatic fill or arbitrary-footage proof",
            "provenance":meta["source_provenance"]["speedboat.webm"],
            "license":meta["license"],"prior_clean_exr_sha256":sha(src),"prior_binary":prior["binary"],
            "selected_pixels":int(select.sum()),"obstruction_pixels":int((cable>0).sum()),
            "donor_offset_working_rgb":OFFSET.tolist(),
            "naive_mse_ideal":float(np.mean((naive[select,:3].astype(np.float64)-clean[select,:3])**2)),
            "file_sha256":{p.name:sha(p) for p in out.iterdir()}}
    (out/"prepared.json").write_text(json.dumps(fields,indent=2)+"\n")
    print(json.dumps({k:v for k,v in fields.items() if k!="file_sha256"},indent=2))

def visual(out, images, error):
    from PIL import Image,ImageDraw,ImageFont
    def display(a):
        a = np.clip(a[:,:,:3],0,1)
        a = np.where(a<=.0031308,12.92*a,1.055*a**(1/2.4)-.055)
        return Image.fromarray(np.uint8(np.round(a*255)))
    im=Image.new("RGB",(1016,702),(13,18,28))
    draw=ImageDraw.Draw(im)
    title=ImageFont.load_default(size=24);cap=ImageFont.load_default(size=17);small=ImageFont.load_default(size=14)
    draw.text((18,10),"KIMO / Registered donor patch: gradient-domain cleanup",font=title,fill=(237,245,255))
    draw.text((18,42),"Controlled CC0 speedboat frame; cable authored for the test, clean donor supplied.",font=small,fill=(173,193,216))
    for i,(name,a) in enumerate(images):
        x=18+(i%2)*496;y=92+(i//2)*300
        draw.text((x,y-24),name,font=cap,fill=(202,224,245))
        im.paste(display(a).resize((480,270),Image.Resampling.LANCZOS),(x,y))
    draw.text((18,674),f"Native patch vs clean max linear RGB error {error:.2e}; untouched complement pixel-identical.",font=small,fill=(165,223,183))
    im.save(out/"comparison.png")

def run(binary,out):
    meta=json.loads((out/"prepared.json").read_text())
    for p,h in meta["file_sha256"].items():assert sha(out/p)==h
    for name in ["actual-before.exr","actual-hard-paste.exr","actual-poisson.exr","edit.kimo.json","proof.json","comparison.png"]:
        if (out/name).exists():raise FileExistsError(out/name)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"))
    from mcp_client import Kimo
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call
        c("new_project",width=W,height=H,fps=24)
        c("project_set",render_quality="current")
        c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})
        def clip(name):
            a=c("import_media",path=str(out/f"{name}.kimopx"))["asset_id"]
            tr=c("add_track")["track_id"]
            return c("add_clip",track_id=tr,asset_id=a,source_type="media",start=0,duration=1,fit="stretch")["clip_id"]
        source=clip("obstructed")
        def render(name):
            r=c("render_float_exr",time=.5,path=str(out/f"{name}.exr"))
            assert not r["output_transform_applied"]
        render("actual-before")
        donor=clip("donor");region=clip("region")
        inputs=[{"id":"donor","type":"input"},{"id":"region","type":"input"}]
        def graph(nodes,output):
            return {"nodes":inputs+nodes,"output":output}
        naive=graph([{"id":"hard-mask","type":"mask_apply","inputs":{"source":"donor","mask":"region"},"params":{"channel":"alpha"}},
                     {"id":"composite","type":"alpha_composite","inputs":{"source":"hard-mask","backdrop":"__frame__"},"params":{"op":"source_over"}}],"composite")
        fx=c("add_vfx_graph",clip_id=source,graph=naive,clip_inputs={"donor":donor,"region":region},hide_inputs=True,fade=0)["effect_id"]
        render("actual-hard-paste")
        patch=graph([{"id":"gradient-patch","type":"poisson_patch","inputs":{"source":"__frame__","donor":"donor","region":"region"},
                      "params":{"guidance":"donor","tolerance":1e-9,"iterations":2048}}],"gradient-patch")
        c("add_vfx_graph",clip_id=source,effect_id=fx,graph=patch,clip_inputs={"donor":donor,"region":region},hide_inputs=True,fade=0)
        c("save_project",path=str(out/"edit.kimo.json"))
        render("actual-poisson")
    clean,source,donor,mask=[read_exr(out/f"{name}.exr") for name in PLATES]
    before,hard,after=[read_exr(out/f"{name}.exr") for name in ["actual-before","actual-hard-paste","actual-poisson"]]
    select=mask[:,:,3]>=.5
    assert np.array_equal(before,source)
    expected_hard=np.where(select[:,:,None],donor,source)
    assert np.array_equal(hard,expected_hard)
    assert np.array_equal(after[~select],source[~select])
    assert np.all(after[:,:,3]==1)
    actual=after[:,:,:3].astype(np.float64);truth=clean[:,:,:3].astype(np.float64);d=donor[:,:,:3].astype(np.float64)
    maximum=float(np.max(np.abs(actual-truth)))
    # Independent absolute-color five-point residual on actual stored floats,
    # not the correction-space PCG used by the engine.
    def lap(v):return 4*v[1:-1,1:-1]-v[:-2,1:-1]-v[2:,1:-1]-v[1:-1,:-2]-v[1:-1,2:]
    residual=(lap(actual)-lap(d))[select[1:-1,1:-1]]
    residual_max=float(np.max(np.abs(residual)))
    assert maximum<2e-5,(maximum,residual_max)
    assert residual_max<2e-5,residual_max
    mse=lambda a:float(np.mean((a[select,:3].astype(np.float64)-truth[select])**2))
    report={**meta,"binary":binary.name,"max_abs_error_vs_clean":maximum,
            "actual_float_absolute_dirichlet_residual_max":residual_max,
            "outside_region_bit_exact_pixels":int((~select).sum()),
            "before_region_mse":mse(before),"hard_paste_region_mse":mse(hard),
            "gradient_patch_region_mse":mse(after),"hard_paste_exact_oracle":True}
    visual(out,[("Actual clean reference",clean),("Authored cable on real footage",before),("Hard donor paste / visible color seam",hard),("Actual Kimo gradient-domain patch",after)],maximum)
    report["output_sha256"]={p.name:sha(p) for p in out.iterdir() if p.name not in meta["file_sha256"]}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if "sha256" not in k},indent=2))
if __name__=="__main__":
    pa=argparse.ArgumentParser();sub=pa.add_subparsers(dest="command",required=True)
    p=sub.add_parser("prepare");p.add_argument("prior",type=Path);p.add_argument("out",type=Path)
    p=sub.add_parser("run");p.add_argument("binary",type=Path);p.add_argument("out",type=Path)
    a=pa.parse_args()
    if a.command=="prepare":prepared(a.prior.resolve(),a.out.resolve())
    else:run(a.binary.resolve(),a.out.resolve())

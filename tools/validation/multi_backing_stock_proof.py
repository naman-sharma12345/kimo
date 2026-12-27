#!/usr/bin/env python3
"""Native multi-backing extraction on two actual licensed CC0 textures.

The repeated capture/clean backing pairs, fractional alpha, and diagonal RGB
transmission are deliberately independently authored from known optical
coefficients. This is not a natural multi-camera capture, automatic single-
shot matting, inferred transparency from real footage, or physical refraction.
Full native graph FLOAT EXRs are checked against independent full-raster
truth, heldout-only perturbation, and rejection cases.
"""
import argparse,copy,hashlib,json,os,struct,sys
from pathlib import Path
os.environ.setdefault("OPENBLAS_NUM_THREADS","1")
import numpy as np
import OpenEXR
from PIL import Image,ImageDraw,ImageFont
from planar_donor_stock_proof import W,H,ffmpeg,sha
from verified_lens_stock_proof import read_rgba

PROVENANCE={"speedboat.webm":{"sha1":"c696ff910e3b1f0812b418f39902f472d5be1b8b","sha256":"54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb","author":"bellergy","page":"https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm","license":"CC0 1.0"},"mthood.webm":{"sha1":"3835d09b8ed499b1f808c39789da5be9c7990381","sha256":"594a274c6913561522863d3b0cf0e2e7721805813bf17d6ed4e9a3310bab3ba6","author":"Pastelitodepapa","page":"https://commons.wikimedia.org/wiki/File:Mt_Hood_Aerial_View.webm","license":"CC0 1.0"}}
ROLES=[("capture0","backing0"),("capture1","backing1"),("capture2","backing2"),("heldout_capture","heldout_backing")]
GATES={"min_training_span":.15,"min_holdout_separation":.15,"max_training_residual":2e-6,"max_holdout_residual":2e-6}


def rgba(rgb,alpha=1.):
    a=np.empty((H,W,4),dtype="<f4");a[:,:,:3]=rgb;a[:,:,3]=alpha;return a


def write(path,p):
    p=np.ascontiguousarray(p,dtype="<f4");assert p.shape==(H,W,4) and np.isfinite(p).all()
    path.write_bytes(b"KIMOPX01"+struct.pack("<II",W,H)+p.tobytes())


def source(path):
    p=PROVENANCE[path.name];assert sha(path)==p["sha256"] and hashlib.sha1(path.read_bytes()).hexdigest()==p["sha1"]
    raw=ffmpeg(["-threads","1","-i",path,"-vf",f"scale={W}:{H}:force_original_aspect_ratio=increase:flags=lanczos,crop={W}:{H}","-frames:v","1","-an","-pix_fmt","rgb48le","-f","rawvideo","pipe:1"])
    rgb=np.frombuffer(raw,dtype="<u2").reshape(H,W,3).astype(np.float64)/65535.
    # Explicit authored SDR-texture interpretation, not a camera radiometry
    # measurement. Author the fixture in declared Rec709/sRGB linear RGB.
    return np.where(rgb<=.04045,rgb/12.92,((rgb+.055)/1.055)**2.4).astype(np.float32)


def smooth(x):x=np.clip(x,0,1);return x*x*(3-2*x)


def prepare(stock,out):
    out.mkdir(parents=True,exist_ok=False);ocean=source(stock/"speedboat.webm");mountain=source(stock/"mthood.webm")
    yy,xx=np.mgrid[:H,:W];x=xx+.5;y=yy+.5
    # Rotated oval, soft boundary, several delicate artist-authored wisps.
    cx=(x-157)*.97+(y-89)*.24;cy=-(x-157)*.24+(y-89)*.97
    r=np.hypot(cx/102,cy/62);core=smooth((1.04-r)/.16)
    wisps=[]
    for j in range(5):
        curve=80+8*j+17*np.sin((x-220)*.032+j*.35);d=np.abs(y-curve)
        wisps.append(smooth((1.65-d)/1.65)*smooth((x-219)/18)*smooth((307-x)/22)*(.3+.08*j))
    a=np.round(np.maximum(core,np.maximum.reduce(wisps))*256).astype(np.float32)/256.
    clear=a==0;assert np.any(a==1) and np.any((a>0)&(a<1)) and np.any(clear)
    rim=(smooth((1.03-r)/.035)-smooth((.94-r)/.055)).clip(0,1)*a
    f=mountain.astype(np.float64)*1.35+rim[:,:,None]*np.array([.65,.92,1.8]);f[:,:,0]-=.15*rim
    p_scalar=a[:,:,None].astype(np.float64)*f
    tau_scalar=np.repeat((1-a)[:,:,None],3,axis=2).astype(np.float64)
    # Colored flat transmission, no displaced target sampling. A visible
    # luminous rim is additive P and independent of actual backing variation.
    tau_chroma=1-a[:,:,None].astype(np.float64)*np.array([.65,.28,.09])
    p_chroma=a[:,:,None].astype(np.float64)*np.array([.012,.065,.14])+rim[:,:,None]*np.array([1.8,.7,.23])
    # Signed/HDR texture-dependent term, not just a constant attenuation.
    p_chroma+=a[:,:,None].astype(np.float64)*mountain.astype(np.float64)*np.array([-.06,.12,.04])
    bases=np.array([[.08,.72,.12],[.82,.15,.85],[1.4,1.1,1.65],[.4,.43,.47]],np.float64)
    backing=[(base+.03*ocean+.012*mountain).astype(np.float32) for base in bases]
    target=rgba(ocean);write(out/"target.kimopx",target)
    write(out/"foreground-texture.kimopx",rgba(mountain));models={}
    for model,p,tau in [("scalar",p_scalar,tau_scalar),("chromatic",p_chroma,tau_chroma)]:
        d=out/model;d.mkdir();plates={}
        for j,(cr,br) in enumerate(ROLES):
            plates[br]=rgba(backing[j]);plates[cr]=rgba(p+tau*backing[j].astype(np.float64));write(d/f"{br}.kimopx",plates[br]);write(d/f"{cr}.kimopx",plates[cr]);
        plates["target"]=target
        expected={"composite":rgba(p+tau*ocean.astype(np.float64)),"associated_foreground":rgba(p),"transmittance":rgba(tau)}
        if model=="scalar":expected.update(matte=rgba(np.repeat(a[:,:,None],3,axis=2)),cutout=rgba(p,a))
        models[model]={"plates":plates,"expected":expected,"p":p,"tau":tau}
    np.savez_compressed(out/"independent-truth.npz",alpha=a,clear=clear,mountain=mountain,target=target,
        **{f"{m}-{k}":v for m,d in models.items() for k,v in d["expected"].items()})
    return models,a,clear,mountain,target


def graph(roles,model,mode):
    params={"model":model,"output":mode,**GATES}
    if mode=="cutout":params["min_positive_alpha"]=.001
    nodes=[{"id":k,"type":"input"} for k in roles]+[{"id":"extract","type":"multi_backing_extract","inputs":{k:k for k in roles},"params":params}]
    return {"nodes":nodes,"output":"extract"}


def cfg(c):
    c("new_project",width=W,height=H,fps=25);c("project_set",render_quality="current",hdr_tonemap=False,color_tag_sanity=False,frame_blend_conform=False,adaptive_denoise=False)
    c("set_color_pipeline",settings={"enabled":True,"input_gamut":0,"input_transfer":0,"working_gamut":0,"tone_map":False,"gamut_compress":False})


def media(c,path):
    a=c("import_media",path=str(path))["asset_id"];t=c("add_track")["track_id"]
    return c("add_clip",track_id=t,asset_id=a,source_type="media",start=0.,duration=1.,fit="stretch")["clip_id"]


def roles_paths(out,model,mode,ntrain=3,override=None):
    roles=[k for pair in ROLES[:ntrain] for k in pair]+list(ROLES[-1]);paths={r:out/model/f"{r}.kimopx" for r in roles}
    if mode=="composite":paths["target"]=out/"target.kimopx"
    if override:paths.update(override)
    return paths


def compute(Kimo,binary,out,model,mode,tag,ntrain=3,override=None,bad=None,structure=None,save=False):
    paths=roles_paths(out,model,mode,ntrain,override);dest=out/tag
    with Kimo(exe=str(binary),timeout=180) as k:
        c=k.call;cfg(c);clips={role:media(c,p) for role,p in paths.items()}
        tr=c("add_track")["track_id"];host=c("add_clip",track_id=tr,source_type="solid",color=[0.,0.,0.],start=0.,duration=1.)["clip_id"]
        g=graph(clips,model,mode);args={"clip_id":host,"graph":g,"clip_inputs":clips,"hide_inputs":True}
        if structure:structure(args)
        try:
            fx=c("add_vfx_graph",**args)["effect_id"]
            # Exercise the actual transparent native float export, so cutout
            # alpha/P are tested rather than discarded by an opaque canvas.
            if save:c("save_project",path=str(out/f"{tag}.kimo.json"))
            reply=c("export_scene_linear_exr_sequence",dest_dir=str(dest),start_frame=0,frame_count=1,alpha_mode="associated")
        except Exception as e:
            if bad and bad in str(e):
                assert not dest.exists();return str(e)
            raise
        if bad:raise AssertionError(f"{tag} unexpectedly passed")
        assert reply["transparent_canvas"] and reply["alpha_mode"]=="associated"
        assert sha(dest/"manifest.json")==reply["manifest_sha256"]
        f=json.loads((dest/"manifest.json").read_text())["frames"][0];p=dest/f["file"];assert sha(p)==f["sha256"]
        return read_rgba(p)


def as_display(rgb,linear=True):
    a=np.clip(rgb[:,:,:3],0,1)
    if linear:a=np.where(a<=.0031308,12.92*a,1.055*np.power(a,1/2.4)-.055)
    return Image.fromarray(np.uint8(np.rint(a*255)))


def panel(out,models,a,mountain,target,actual,stats):
    im=Image.new("RGB",(1364,510),(14,22,31));d=ImageDraw.Draw(im);title=ImageFont.load_default(size=23);text=ImageFont.load_default(size=15);sub=ImageFont.load_default(size=17)
    d.text((16,10),"KIMO / Verified multi-backing foreground and colored transmission",font=title,fill="#ecf4fa")
    d.text((16,42),"Real CC0 mountain/ocean textures plus explicitly authored capture geometry and transmission; not measured natural transparency.",font=text,fill="#b8cbd9")
    tiles=[("CC0 mountain foreground texture",rgba(mountain),True),("Scalar: one backing capture",models["scalar"]["plates"]["capture0"],True),("Actual native scalar alpha",actual["scalar-matte"],False),("Actual native scalar recomposite",actual["scalar-composite"],True),
           ("CC0 novel target stock plate",target,True),("Chromatic: one backing capture",models["chromatic"]["plates"]["capture0"],True),("Actual native RGB transmission",actual["chromatic-transmittance"],False),("Actual native chromatic composite",actual["chromatic-composite"],True)]
    for i,(name,img,linear) in enumerate(tiles):
        x=16+(i%4)*336;y=84+(i//4)*213
        d.text((x,y-23),name,font=sub,fill="#e4edf4");im.paste(as_display(img,linear),(x,y))
    d.text((16,486),f"Scalar max full-raster error {stats['scalar-composite']['max_rgba_error']:.3g} | Chromatic {stats['chromatic-composite']['max_rgba_error']:.3g} | Both preserved {stats['scalar-composite']['exact_outside_pixels']:,} exterior pixels exactly",font=text,fill="#a6e4d6")
    im.save(out/"comparison.png")


def run(binary,stock,out):
    models,a,clear,mountain,target=prepare(stock,out)
    sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"examples"));from mcp_client import Kimo
    os.environ["KIMO_INLINE_IMAGES"]="0";os.environ["KIMO_OBSERVE"]="off"
    # Independent native direct source check for the actual target and one
    # captured/backing field per optical model, not just expected data math.
    source_error={}
    for label,p,v in [("target",out/"target.kimopx",target),("scalar-capture0",out/"scalar/capture0.kimopx",models["scalar"]["plates"]["capture0"]),("chromatic-heldout",out/"chromatic/heldout_capture.kimopx",models["chromatic"]["plates"]["heldout_capture"])]:
        with Kimo(exe=str(binary),timeout=120) as k:
            cfg(k.call);media(k.call,p);dst=out/f"source-{label}.exr";k.call("render_float_exr",time=0.,path=str(dst));native=read_rgba(dst)
        source_error[label]=float(np.max(np.abs(native.astype(np.float64)-v)));assert np.array_equal(native.view(np.uint32),v.view(np.uint32)),label
    actual={};stats={}
    for m,modes in [("scalar",("matte","cutout","composite","associated_foreground")),("chromatic",("composite","transmittance","associated_foreground"))]:
        for mode in modes:
            name=f"{m}-{mode}";f=actual[name]=compute(Kimo,binary,out,m,mode,name,save=mode=="composite");v=models[m]["expected"][mode];err=float(np.max(np.abs(f.astype(np.float64)-v)))
            assert err<2e-6,(name,err);row={"complete_pixels":W*H,"max_rgba_error":err}
            if mode=="composite":
                outside=int(np.all(f[clear].view(np.uint32)==target[clear].view(np.uint32),axis=-1).sum());assert outside==int(clear.sum());row["exact_outside_pixels"]=outside
            if mode=="cutout":assert np.all(f[clear].view(np.uint32)==0)
            stats[name]=row
    # Explicit small allowed holdout-only perturbation. Native output must
    # remain byte-exact in float words, not simply statistically similar.
    badpath=out/"variants";badpath.mkdir();i=(H//2,W//2);v=models["scalar"]["plates"]["heldout_capture"].copy();v[i][0]+=np.float32(5e-7);p=badpath/"heldout-small.kimopx";write(p,v)
    f=compute(Kimo,binary,out,"scalar","composite","heldout-small",override={"heldout_capture":p});assert np.array_equal(f.view(np.uint32),actual["scalar-composite"].view(np.uint32))
    two=compute(Kimo,binary,out,"scalar","composite","two-training-pairs",ntrain=2);twoerr=float(np.max(np.abs(two.astype(np.float64)-models["scalar"]["expected"]["composite"])));assert twoerr<2e-6
    refusals={}
    v[i][0]+=np.float32(.02);p=badpath/"heldout-corrupt.kimopx";write(p,v)
    refusals["changed_heldout"]=compute(Kimo,binary,out,"scalar","composite","reject-heldout",override={"heldout_capture":p},bad="held-out pair")
    # Actual independent-but-equal backing files are separate clips; fail the
    # per-pixel contrast gate, not the graph alias check. A repeated heldout
    # backing must also fail before a deceptively small residual can pass.
    p=badpath/"duplicate-backing.kimopx";write(p,models["scalar"]["plates"]["backing0"])
    refusals["no_training_contrast"]=compute(Kimo,binary,out,"scalar","composite","reject-training-contrast",ntrain=2,override={"backing1":p},bad="training backing contrast")
    refusals["no_independent_holdout_backing"]=compute(Kimo,binary,out,"scalar","composite","reject-heldout-contrast",override={"heldout_backing":p},bad="held-out backing")
    v=models["scalar"]["plates"]["heldout_capture"].copy();v[i][3]=.5;p=badpath/"partial-coverage.kimopx";write(p,v)
    refusals["nonopaque_capture"]=compute(Kimo,binary,out,"scalar","composite","reject-nonopaque",override={"heldout_capture":p},bad="exactly opaque alpha")
    # Same actual color transmission captures cannot be disguised as an
    # ordinary scalar-alpha extraction: reject incompatible train fit.
    refusals["chromatic_as_scalar"]=compute(Kimo,binary,out,"chromatic","composite","reject-scalar-on-colored",structure=lambda a:a["graph"]["nodes"][-1]["params"].update(model="scalar"),bad="training pair")
    refusals["clip_alias"]=compute(Kimo,binary,out,"scalar","composite","reject-alias",structure=lambda a:a["clip_inputs"].update(heldout_capture=a["clip_inputs"]["capture1"]),bad="alias")
    overrides={}
    for cr,br in ROLES:
        v=models["scalar"]["plates"][cr].copy();v[i][:3]=.05+1.1*models["scalar"]["plates"][br][i][:3];p=badpath/f"nonphysical-{cr}.kimopx";write(p,v);overrides[cr]=p
    refusals["nonphysical_transmittance"]=compute(Kimo,binary,out,"scalar","composite","reject-nonphysical",override=overrides,bad="nonphysical scalar transmission")
    panel(out,models,a,mountain,target,actual,stats)
    report={"binary_sha256":sha(binary),"openexr_sdk":OpenEXR.__version__,"scope":"Actual CC0 source textures, independently authored repeated capture/backing and alpha/colored transmission; no captured geometry, natural transparency inference, refraction or changing illumination claim.","provenance":PROVENANCE,"raster":[W,H],"fractional_alpha_pixels":int(((a>0)&(a<1)).sum()),"exact_clear_pixels":int(clear.sum()),"native_direct_source_max_rgba_errors":source_error,"native_full_raster":stats,"heldout_only_small_perturbation_output_bit_identical":True,"two_training_pairs_max_rgba_error":twoerr,"refusals":refusals,"gates":GATES,
            "files_sha256":{str(p.relative_to(out)):sha(p) for p in out.rglob("*") if p.is_file()}}
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n");print(json.dumps({k:v for k,v in report.items() if k!="files_sha256"},indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser(description=__doc__);a.add_argument("binary",type=Path);a.add_argument("stock",type=Path);a.add_argument("out",type=Path);p=a.parse_args();run(p.binary.resolve(),p.stock.resolve(),p.out.resolve())

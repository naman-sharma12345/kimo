#!/usr/bin/env python3
"""Genuinely foreign standard USD lookdev edited externally, consumed by native
CG/receiver composite over a reviewed CC0 video frame. Optional --sdk-only
authors/imports the two DCC stages without invoking the native renderer.
"""
import argparse
import json
import math
from pathlib import Path

from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdRender, UsdShade
from foreign_scene_usd_reference import material, convert_cli, sha, METERS

W, H = 320, 180


def torus(stage, path, material_, r, tube, nu=32, nv=12):
    mesh = UsdGeom.Mesh.Define(stage, path)
    pts, normals, uv = [], [], []
    for i in range(nu+1):
        u = math.tau*(i%nu)/nu
        for j in range(nv+1):
            v = math.tau*(j%nv)/nv
            pts.append(Gf.Vec3f((r+tube*math.cos(v))*math.cos(u),
                                (r+tube*math.cos(v))*math.sin(u),tube*math.sin(v)))
            normals.append(Gf.Vec3f(math.cos(u)*math.cos(v),math.sin(u)*math.cos(v),math.sin(v)))
            uv.append(Gf.Vec2f(i/nu,j/nv))
    idx = []
    for i in range(nu):
        for j in range(nv):
            a = i*(nv+1)+j
            b = (i+1)*(nv+1)+j
            idx.extend([a,b,b+1,a,b+1,a+1])
    mesh.CreatePointsAttr(pts)
    mesh.CreateNormalsAttr(normals)
    mesh.SetNormalsInterpolation("vertex")
    mesh.CreateFaceVertexIndicesAttr(idx)
    mesh.CreateFaceVertexCountsAttr([3]*(len(idx)//3))
    mesh.CreateSubdivisionSchemeAttr("none")
    mesh.CreateOrientationAttr("rightHanded")
    mesh.CreateDoubleSidedAttr(False)
    mesh.CreateExtentAttr([Gf.Vec3f(*(f(p[k] for p in pts) for k in range(3))) for f in (min,max)])
    pv = UsdGeom.PrimvarsAPI(mesh).CreatePrimvar("st",Sdf.ValueTypeNames.TexCoord2fArray,"vertex")
    pv.Set(uv)
    UsdShade.MaterialBindingAPI.Apply(mesh.GetPrim()).Bind(material_)


def create(path, edited):
    s = Usd.Stage.CreateInMemory(".usda")
    root = UsdGeom.Xform.Define(s,"/Design")
    s.SetDefaultPrim(root.GetPrim())
    UsdGeom.SetStageUpAxis(s, "Y")
    UsdGeom.SetStageMetersPerUnit(s,METERS)
    UsdGeom.Scope.Define(s,"/Design/Looks")
    enamel = material(s,"/Design/Looks/Enamel",(.035,.30,.38) if not edited else (.76,.20,.06), .68,.29)
    gold = material(s,"/Design/Looks/Gold",(.83,.54,.22),.72,.33)
    ceramic = material(s,"/Design/Looks/Ceramic",(.19,.045,.038),.28,.24)
    group = UsdGeom.Xform.Define(s,"/Design/Art")
    group.AddTranslateOp().Set(Gf.Vec3d(.1,-.05,-.1))
    def place(name, t, r, scale, mat, major,tube, nu=32,nv=12):
        p="/Design/Art/"+name
        xf=UsdGeom.Xform.Define(s,p)
        xf.AddTranslateOp().Set(Gf.Vec3d(*t))
        xf.AddRotateXYZOp().Set(Gf.Vec3f(*r))
        xf.AddScaleOp().Set(Gf.Vec3f(*scale))
        torus(s,p+"/Ring",mat,major,tube,nu,nv)
    place("Hero",(.35 if not edited else .85,-.45,-4.35),(17.,24. if not edited else -31.,-21.),(1.04,1.,1.),enamel,.64,.15)
    place("Gold",(1.1,-.52,-4.82),(-11.,-29.,19.),(-1.0,.96,1.03),gold,.57,.12)
    place("Small",(1.96,-.97,-4.55),(10.,-35.,8.),(1.,1.,1.),ceramic,.26,.11,24,10)
    camera=UsdGeom.Camera.Define(s,"/Design/Cam")
    camera.CreateHorizontalApertureAttr(32.)
    camera.CreateVerticalApertureAttr(18.)
    camera.CreateFocalLengthAttr(26.)
    camera.CreateClippingRangeAttr(Gf.Vec2f(.1,100.))
    UsdGeom.Scope.Define(s,"/Design/Lights")
    for name,angle,rgb,power,exposure in [
        ("Key",(-23.,37. if not edited else 22.,0.),(.91,.96,1.),5.8,.2 if not edited else .7),
        ("Rim",(15.,-55.,0.),(.44,.68,1.),3.4,.4),
    ]:
        l=UsdLux.DistantLight.Define(s,"/Design/Lights/"+name)
        l.AddRotateXYZOp().Set(Gf.Vec3f(*angle))
        l.CreateAngleAttr(0.)
        l.CreateNormalizeAttr(True)
        l.CreateColorAttr(Gf.Vec3f(*rgb))
        l.CreateIntensityAttr(power)
        l.CreateExposureAttr(exposure)
    settings=UsdRender.Settings.Define(s,"/Design/Settings")
    settings.CreateResolutionAttr(Gf.Vec2i(W,H))
    settings.CreateCameraRel().SetTargets([camera.GetPath()])
    s.SetMetadata("renderSettingsPrimPath",str(settings.GetPath()))
    raw=s.GetRootLayer().ExportToString()
    assert "kimo:" not in raw
    path.write_text(raw,encoding="utf-8")


def panel(out,plate,first,second,report):
    from PIL import Image,ImageDraw,ImageFont
    from scene_registered_composite_stock import display
    image=Image.new("RGB",(1440,965),"#111822")
    d=ImageDraw.Draw(image)
    fp=Path("/usr/share/fonts/truetype/artifacts/inter/Inter_400Regular.ttf")
    def txt(x,y,s,n=23,c="#eef4f8"):
        font=ImageFont.truetype(str(fp),n) if fp.is_file() else ImageFont.load_default(size=n)
        d.text((x,y),s,font=font,fill=c)
    def show(p,x,y,w,h):
        image.paste(display(p).resize((w,h),Image.Resampling.LANCZOS),(x,y))
        d.rectangle((x,y,x+w,y+h),outline="#354456",width=1)
    txt(45,26,"KIMO  /  STUDIO INTERCHANGE",24,"#68e2cb")
    txt(45,64,"From a standard USD scene to a native shot",42)
    txt(45,122,"Actual foreign geometry, scalar materials, camera and light edits over CC0 aerial footage",23,"#a6b5c5")
    show(first,45,185,660,371)
    show(second,735,185,660,371)
    txt(45,568,"01  First external USD lookdev",25)
    txt(735,568,"02  Revised USD material, pose and light",25)
    show(plate,45,619,423,238)
    txt(45,867,"Reviewed original video plate",21)
    d.rounded_rectangle((495,619,1395,890),radius=12,fill="#1a2a38")
    txt(521,643,f"{report['edited_pixels']:,}",43,"#68e2cb")
    txt(521,695,"frame-pixels changed by actual external USD edits",24)
    txt(521,743,f"{report['native_triangles']:,} imported triangles • stable editable native IDs",23)
    txt(521,784,"Native registered physical shadows on artist-authored plane",23)
    txt(521,825,f"{report['first']['unchanged_rgba_pixels']:,} original RGBA pixels unchanged in first shot",22,"#a6b5c5")
    txt(45,914,"bellergy / CC0 1.0 • Numeric scene-linear lookdev; not inferred water depth or renderer parity.",20,"#a6b5c5")
    image.save(out/"native-foreign-usd-stock-panel.png")


def run(out,exe=None,source=None):
    out.mkdir(parents=True,exist_ok=False)
    a=out/"foreign-original.usda"; b=out/"foreign-edited.usda"
    for p,edited in [(a,False),(b,True)]:create(p,edited)
    original=convert_cli(a,out/"reexport-original.usda")
    edited=convert_cli(b,out/"reexport-edited.usda")
    assert original["export_args"]["ids"]==edited["export_args"]["ids"]
    for name,value in [("original-native-descriptor",original),("edited-native-descriptor",edited)]:
        (out/(name+".json")).write_text(json.dumps(value,indent=2)+"\n")
    report=dict(sdk=list(Usd.GetVersion()),original_usd_sha256=sha(a),edited_usd_sha256=sha(b),
                native_triangles=sum(x["triangles"] for x in original["provenance"]["meshes"]),stable_ids=True)
    if exe:
        assert source
        import numpy as np
        from deep_paired_stock import source_rgb, STOCK_SHA
        from scene_registered_composite_reference import write_plate,read,Kimo
        from scene_registered_composite_study import light
        assert sha(source)==STOCK_SHA
        rgb=source_rgb(source)
        assert rgb.shape==(H,W,3)
        plate=np.concatenate([rgb,np.ones((H,W,1),np.float32)],axis=-1)
        registration=write_plate(out/"reviewed-stock.exr",plate)
        opts=dict(receiver=dict(center=[0.,1.03,7.],normal=[0.,0.,-1.],u_axis=[1.,0.,0.],half_size=[4.6,1.57]),
                  pixel_grid=2,ambient_irradiance=[.19,.23,.28],
                  # Supplemental native area key authored in Kimo after import,
                  # not an imported USD area-light claim.
                  area_lights=[light([-1.7,-2.,1.7],[1.,.5,4.6],[.8,.7],[16.,14.,12.],2)])
        def render(k,name,data):
            path=out/(name+".exr")
            result=k.call("render_scene3d_registered_composite",scene=data["export_args"]["scene"],
                          options=opts,width=W,height=H,gamut_id=0,reference_white_nits=100,
                          plate=registration,path=str(path))
            p=read(path,final=True)
            same=np.all(p.view("u4")==plate.view("u4"),axis=-1)
            stats=result["stats"]
            assert np.array_equal(p[...,3].view("u4"),plate[...,3].view("u4"))
            assert stats["unchanged_pixels"]==int(same.sum()) and stats["foreground_subsamples"]>0 and stats["receiver_blocked_rays"]>0
            return p,dict(exr_sha256=sha(path),unchanged_rgba_pixels=int(same.sum()),native_peak=float(p[...,:3].max()),stats=stats)
        with Kimo(exe=str(exe),timeout=300.) as k:
            first,report["first"]=render(k,"first-native-composite",original)
            second,report["second"]=render(k,"edited-native-composite",edited)
        report.update(binary_sha256=sha(exe),stock_sha256=sha(source),edited_pixels=int(np.any(first.view("u4")!=second.view("u4"),axis=-1).sum()),
                      stock_source="https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm",
                      credit="bellergy / CC0 1.0",source_frame=0,
                      registration_scope="authored image-projection receiver/camera, not recovered sea geometry",
                      lighting_scope="imported standard distant lights plus explicitly authored native supplemental area key and ambient")
        assert report["edited_pixels"]>100
        panel(out,plate,first,second,report)
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))


if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("--out",type=Path,required=True)
    p.add_argument("--exe",type=Path)
    p.add_argument("--stock",type=Path)
    a=p.parse_args()
    assert bool(a.exe)==bool(a.stock),"native render requires both --exe and --stock"
    run(a.out.resolve(),a.exe.resolve() if a.exe else None,a.stock.resolve() if a.stock else None)

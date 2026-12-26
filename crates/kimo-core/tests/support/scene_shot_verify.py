"""Pixar SDK proof of sampled timed native shot context, geometry and camera projection."""
import json
import sys
from pathlib import Path
from pxr import Gf, Usd, UsdGeom, UsdLux, UsdRender

path, oracle = map(Path, sys.argv[1:])
refs = json.loads(oracle.read_text())
codes = [r["code"] for r in refs]
SCALE=2.5

def basis(v,s=1.):return Gf.Vec3d(v[0]*s,-v[1]*s,-v[2]*s)

def check(stage,root):
    assert not stage.GetCompositionErrors()
    nodes=[stage.GetPrimAtPath(root+p) for p in ["/Objects/n_A","/Objects/n_A/n_B","/Objects/n_C"]]
    mesh=[UsdGeom.Mesh(n.GetChild("Asset").GetChild("Mesh")) for n in nodes]
    cam=UsdGeom.Camera(stage.GetPrimAtPath(root+"/Camera"))
    light=UsdLux.DistantLight(stage.GetPrimAtPath(root+"/Lights/Key"))
    settings=UsdRender.Settings(stage.GetPrimAtPath(root+"/Render/Settings"));assert settings.GetCameraRel().GetTargets()[0].pathString==root+"/Camera"
    assert settings.GetResolutionAttr().Get()==(320,180)
    for p in nodes+[cam.GetPrim(),light.GetPrim()]:
        t=p.GetAttribute("xformOp:transform");assert list(t.GetTimeSamples())==codes
        assert t.Get()==t.Get(codes[0])
    for attr in [light.GetIntensityAttr(),light.GetColorAttr()]:
        assert list(attr.GetTimeSamples())==codes and attr.Get()==attr.Get(codes[0])
    child_local=nodes[1].GetAttribute("xformOp:transform")
    assert child_local.Get(codes[0])!=child_local.Get(codes[-1]),"static native child needs animated stage local compensation"
    assert nodes[0].GetChild("Asset").GetPrototype()==nodes[1].GetChild("Asset").GetPrototype()
    max_world=max_pixel=max_light=max_cam=0.
    child_world=None;pixels=0
    for ref in refs:
        t=ref["code"];xc=UsdGeom.XformCache(t)
        lens=cam.GetCamera(t);view=xc.GetLocalToWorldTransform(cam.GetPrim()).GetInverse()
        actual_eye=xc.GetLocalToWorldTransform(cam.GetPrim()).ExtractTranslation()
        max_cam=max(max_cam,(actual_eye-basis(ref["camera"]["eye"],SCALE)).GetLength())
        assert abs(lens.focalLength-ref["camera"]["focal_length"])<1e-6
        assert abs(lens.verticalAperture-ref["camera"]["sensor_height"])<1e-6
        k=ref["lights"][0]
        direction=xc.GetLocalToWorldTransform(light.GetPrim()).TransformDir(Gf.Vec3d(0,0,-1)).GetNormalized()
        max_light=max(max_light,(direction-basis(k["travel_direction"]).GetNormalized()).GetLength())
        color=Gf.Vec3d(light.GetColorAttr().Get(t))*light.GetIntensityAttr().Get(t)
        max_light=max(max_light,(color-Gf.Vec3d(*k["radiance"])).GetLength())
        for i,(m,d) in enumerate(zip(mesh,ref["draws"])):
            world=xc.GetLocalToWorldTransform(m.GetPrim());b=(1,-1,-1);n=d["matrix"]
            for row in range(4):
                for col in range(4):
                    want=n[col][row]*b[row]*b[col] if row<3 and col<3 else (n[col][3]*b[col]*SCALE if row==3 and col<3 else n[col][row])
                    assert abs(world[row][col]-want)<1e-10,(i,row,col,world[row][col],want)
            if i==1:
                if child_world is None:child_world=world
                else:assert all(abs(world[r][c]-child_world[r][c])<1e-10 for r in range(4) for c in range(4))
            for p,want,px in zip(m.GetPointsAttr().Get(t),d["world"],d["pixels"]):
                w=world.Transform(Gf.Vec3d(p));max_world=max(max_world,(w-basis(want,SCALE)).GetLength())
                q=view.Transform(w)
                if px is None:assert -q[2]<lens.clippingRange.min+2e-6
                else:
                    assert -q[2]>=lens.clippingRange.min-2e-6
                    projected=[160+320*lens.focalLength/lens.horizontalAperture*q[0]/(-q[2]),90-180*lens.focalLength/lens.verticalAperture*q[1]/(-q[2]),-q[2]/SCALE]
                    max_pixel=max(max_pixel,max(abs(a-b) for a,b in zip(projected,px)))
                    pixels+=1
    assert pixels>3000 and max_world<8e-6 and max_pixel<.0003 and max_light<5e-7 and max_cam<1e-10,(pixels,max_world,max_pixel,max_light,max_cam)
    return max_world,max_pixel,max_light,max_cam,pixels

stage=Usd.Stage.Open(str(path));assert UsdGeom.GetStageMetersPerUnit(stage)==.01 and UsdGeom.GetStageUpAxis(stage)=="Y"
errors=check(stage,"/World")
relocated=Usd.Stage.CreateInMemory();UsdGeom.SetStageMetersPerUnit(relocated,.01);relocated.SetTimeCodesPerSecond(stage.GetTimeCodesPerSecond());relocated.DefinePrim("/Shot").GetReferences().AddReference(str(path));check(relocated,"/Shot")
crate=path.with_suffix(".usdc");assert stage.GetRootLayer().Export(str(crate));check(Usd.Stage.Open(str(crate)),"/World")
print("OpenUSD exact timed shot cache: max world/pixel/light/camera eye errors and projected vertices",errors,"; relocated+USDC, static child compensated")

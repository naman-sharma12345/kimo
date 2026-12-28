#!/usr/bin/env python3
"""Official Pixar SDK-authored *foreign* scene, seam/pose/light/camera oracle.
Optional --exe uses the resulting editable descriptors in actual native beauty.
No Kimo USDA exporter or private Kimo USD tags author this input stage.
"""
import argparse
import copy
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys

from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdRender, UsdShade

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import foreign_scene_usd_to_kimo as importer

W, H = 160, 90
METERS = .025
MPU = .01
MESH = "/Shot/Layout/Left/Card"
MIRROR = "/Shot/Layout/Mirror/Card"
MATERIAL = "/Shot/Looks/Alloy"
LIGHT = "/Shot/Lights/Key"
CAMERA = "/Shot/Cam"


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def native_vec(v, scale=1.):
    return [float(v[0])*scale, -float(v[1])*scale, -float(v[2])*scale]


def dot(a, b):
    return math.fsum(x*y for x, y in zip(a, b))


def norm(v):
    return math.sqrt(dot(v, v))


def normalized(v):
    n = norm(v)
    return [x/n for x in v]


def cross(a, b):
    return [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]]


def transform(matrix, p):
    return [sum(matrix[i][j]*p[j] for j in range(3))+matrix[i][3] for i in range(3)]


def delta(a, b):
    return max(abs(x-y) for x, y in zip(a, b))


def material(stage, path, rgb, metallic, roughness):
    mat = UsdShade.Material.Define(stage, path)
    shader = UsdShade.Shader.Define(stage, path + "/StandardSurface")
    shader.CreateIdAttr("UsdPreviewSurface")
    ty = Sdf.ValueTypeNames
    for name, type_, value in [
        ("diffuseColor", ty.Color3f, Gf.Vec3f(*rgb)),
        ("metallic", ty.Float, metallic), ("roughness", ty.Float, roughness),
        ("ior", ty.Float, 1.5), ("opacity", ty.Float, 1.),
        ("emissiveColor", ty.Color3f, Gf.Vec3f(0.)),
    ]:
        shader.CreateInput(name, type_).Set(value)
    mat.CreateSurfaceOutput().ConnectToSource(shader.CreateOutput("surface", ty.Token))
    return mat


def create_fixture(path, edited=False):
    s = Usd.Stage.CreateInMemory(".usda")
    root = UsdGeom.Xform.Define(s, "/Shot")
    s.SetDefaultPrim(root.GetPrim())
    UsdGeom.SetStageUpAxis(s, "Y")
    UsdGeom.SetStageMetersPerUnit(s, MPU)
    UsdGeom.Scope.Define(s, "/Shot/Looks")
    mat = material(s, MATERIAL, (.12, .38, .54) if not edited else (.62, .21, .055), .55, .41)
    mat2 = material(s, "/Shot/Looks/Ceramic", (.65, .25, .09), .18, .57)

    def group(path, t, r, scale):
        xf = UsdGeom.Xform.Define(s, path)
        xf.AddTranslateOp().Set(Gf.Vec3d(*t))
        xf.AddRotateXYZOp().Set(Gf.Vec3f(*r))
        xf.AddScaleOp().Set(Gf.Vec3f(*scale))
        return xf

    group("/Shot/Layout", (.3, -.1, -9.), (3., 11., -4.), (1., 1., 1.))
    # Actual nested nonuniform and reflected transforms, with an authored edit.
    group("/Shot/Layout/Left", (-1.9 if not edited else -1.6, -.15, .05),
          (8., -11., 9.), (1.21, .81, .93))
    group("/Shot/Layout/Mirror", (1.9, .2, -.2), (-9., 7., -12.), (-1.03, .92, 1.19))

    for name, mat_, mode in [(MESH, mat, "faceVarying"), (MIRROR, mat2, "vertex")]:
        mesh = UsdGeom.Mesh.Define(s, name)
        points = [(-1.35, -.85, 0.), (1.35, -.85, .06), (1.32, .88, .03), (-1.32, .88, -.04)]
        mesh.CreatePointsAttr(points)
        mesh.CreateFaceVertexCountsAttr([3, 3])
        mesh.CreateFaceVertexIndicesAttr([0, 1, 2, 0, 2, 3])
        ns = [normalized((.10, -.13, 1.)), normalized((-.09, -.17, 1.)),
              normalized((-.05, .12, 1.)), normalized((.19, .13, 1.))]
        if mode == "faceVarying":
            normals = [ns[0], ns[1], ns[2], normalized((.27, .21, 1.)), ns[2], ns[3]]
        else:
            normals = ns
        mesh.CreateNormalsAttr([Gf.Vec3f(*n) for n in normals])
        mesh.SetNormalsInterpolation(mode)
        mesh.CreateSubdivisionSchemeAttr("none")
        mesh.CreateOrientationAttr("rightHanded")
        mesh.CreateDoubleSidedAttr(False)
        mesh.CreateExtentAttr([(-1.35, -.85, -.04), (1.35, .88, .06)])
        pv = UsdGeom.PrimvarsAPI(mesh).CreatePrimvar("st", Sdf.ValueTypeNames.TexCoord2fArray, mode)
        pv.Set([(0., 0.), (1., 0.), (1., 1.), (0., 1.), (2., -.1)] if mode == "faceVarying"
               else [(0., 0.), (1., 0.), (1., 1.), (0., 1.)])
        if mode == "faceVarying":
            pv.SetIndices([0, 1, 2, 4, 2, 3])
        UsdShade.MaterialBindingAPI.Apply(mesh.GetPrim()).Bind(mat_)

    camera = UsdGeom.Camera.Define(s, CAMERA)
    camera.AddTranslateOp().Set(Gf.Vec3d(.12, .08, .28))
    camera.AddRotateXYZOp().Set(Gf.Vec3f(2., -4., 1.5))
    camera.CreateProjectionAttr("perspective")
    camera.CreateHorizontalApertureAttr(32.)
    camera.CreateVerticalApertureAttr(18.)
    camera.CreateFocalLengthAttr(29.)
    camera.CreateClippingRangeAttr(Gf.Vec2f(.2, 120.))
    UsdGeom.Scope.Define(s, "/Shot/Lights")
    for p, color, power, exposure, angle in [
        (LIGHT, (.83, .95, 1.), 5. if not edited else 8., .5, (-18., 31., 0.)),
        ("/Shot/Lights/Fill", (1., .55, .28), 1.2, -.3, (14., -49., 6.)),
    ]:
        light = UsdLux.DistantLight.Define(s, p)
        light.AddRotateXYZOp().Set(Gf.Vec3f(*angle))
        light.CreateNormalizeAttr(True)
        light.CreateAngleAttr(0.)
        light.CreateColorAttr(Gf.Vec3f(*color))
        light.CreateIntensityAttr(power)
        light.CreateExposureAttr(exposure)
    settings = UsdRender.Settings.Define(s, "/Shot/Settings")
    settings.CreateResolutionAttr(Gf.Vec2i(W, H))
    settings.CreatePixelAspectRatioAttr(1.)
    settings.CreateCameraRel().SetTargets([camera.GetPath()])
    s.SetMetadata("renderSettingsPrimPath", str(settings.GetPath()))
    text = s.GetRootLayer().ExportToString()
    assert "kimo:" not in text and "_Library" not in text
    path.write_text(text, encoding="utf-8")
    return s


def convert_cli(path, target, digest=None, ok=True):
    args = [sys.executable, str(ROOT/"tools"/"foreign_scene_usd_to_kimo.py"), str(path),
            "--sha256", digest or sha(path), "--meters-per-scene-unit", str(METERS),
            "--target-path", str(target), "--gamut-id", "0", "--reference-white-nits", "100"]
    r = subprocess.run(args, capture_output=True, text=True, timeout=30)
    if not ok:
        assert r.returncode != 0 and not r.stdout and "foreign scene conversion refused:" in r.stderr, (r.returncode, r.stdout, r.stderr)
        return r.stderr.strip()
    assert r.returncode == 0, r.stderr
    assert not target.exists()
    d = json.loads(r.stdout)
    assert d["schema"] == importer.SCHEMA and d["provenance"]["input_sha256"] == sha(path)
    assert d["required_beauty_tags"] == dict(gamut_id=0, reference_white_nits=100.)
    return d


def camera_native(c, world):
    # Independently rotate native relative vector by inverse Ry(pan) Rx(tilt) Rz(roll).
    def rx(a):
        co, si = math.cos(a), math.sin(a)
        return [[1, 0, 0], [0, co, -si], [0, si, co]]
    def ry(a):
        co, si = math.cos(a), math.sin(a)
        return [[co, 0, si], [0, 1, 0], [-si, 0, co]]
    def rz(a):
        co, si = math.cos(a), math.sin(a)
        return [[co, -si, 0], [si, co, 0], [0, 0, 1]]
    def mv(m, v):
        return [dot(row, v) for row in m]
    q = [world[i]-c["eye"][i] for i in range(3)]
    for a, f in [(c["pan"], ry), (c["tilt"], rx), (c["roll"], rz)]:
        q = mv(f(-math.radians(a)), q)
    f = H*c["focal_length"]/c["sensor_height"]
    return [W/2+f*q[0]/q[2], H/2+f*q[1]/q[2], q[2]]


def independent_oracle(path, result):
    """SDK direct evaluations, not converter helper calls; also create independent
    world-baked scene with original material numerics and corner-expanded topology."""
    stage = Usd.Stage.Open(str(path))
    cache = UsdGeom.XformCache()
    camera = UsdGeom.Camera.Get(stage, CAMERA)
    lens = camera.GetCamera()
    camera_inv = cache.GetLocalToWorldTransform(camera.GetPrim()).GetInverse()
    scale = UsdGeom.GetStageMetersPerUnit(stage)/METERS
    data = result["export_args"]
    scene = data["scene"]
    baked = copy.deepcopy(scene)
    rows = []
    max_world = max_normal = max_project = max_matrix = max_light = 0.
    checked = 0
    for ni, entry in enumerate(result["provenance"]["meshes"]):
        usd_mesh = UsdGeom.Mesh.Get(stage, entry["source_path"])
        x = cache.GetLocalToWorldTransform(usd_mesh.GetPrim())
        nxf = x.GetInverse().GetTranspose()
        matrix_expected = [[float(x[j][i])*[1,-1,-1][i]*[1,-1,-1][j] for j in range(3)]
                           + [native_vec(x.ExtractTranslation(), scale)[i]] for i in range(3)] + [[0,0,0,1]]
        node = scene["nodes"][ni]
        max_matrix = max(max_matrix, *(delta(a,b) for a,b in zip(node["world"], matrix_expected)))
        source = scene["sources"][node["source"]]["stream"]
        pts = usd_mesh.GetPointsAttr().Get()
        indices = list(usd_mesh.GetFaceVertexIndicesAttr().Get())
        normals = usd_mesh.GetNormalsAttr().Get()
        vertn = usd_mesh.GetNormalsInterpolation() == "vertex"
        st = UsdGeom.PrimvarsAPI(usd_mesh).GetPrimvar("st").ComputeFlattened()
        vertuv = UsdGeom.PrimvarsAPI(usd_mesh).GetPrimvar("st").GetInterpolation() == "vertex"
        shader = UsdShade.MaterialBindingAPI(usd_mesh.GetPrim()).ComputeBoundMaterial()[0].GetSurfaceOutput().GetConnectedSource()[0]
        shader = UsdShade.Shader(shader.GetPrim())
        mat = scene["materials"][node["material"]]
        assert mat["albedo"] == list(shader.GetInput("diffuseColor").Get())
        assert mat["metallic"] == shader.GetInput("metallic").Get()
        assert mat["roughness"] == shader.GetInput("roughness").Get()
        vs = []
        baked_vertices = []
        seen = {}
        for ci, point_index in enumerate(indices):
            i = ci//3
            v = source["vertices"][source["indices"][i][ci%3]]
            p = pts[point_index]
            n = normals[point_index if vertn else ci]
            uv = list(st[point_index if vertuv else ci])
            expected_local = [f32(q) for q in native_vec(p, scale)]
            expected_normal = native_vec(n)
            assert v["position"] == expected_local and v["uv"] == uv and v["normal"] == expected_normal
            assert abs(dot(v["normal"], v["tangent"][:3])) < 2e-7 and abs(norm(v["tangent"][:3])-1) < 2e-7
            wp = x.Transform(Gf.Vec3d(*p))
            wn = nxf.TransformDir(Gf.Vec3d(*n)).GetNormalized()
            native_world = native_vec(wp, scale)
            native_n = native_vec(wn)
            max_world = max(max_world, delta(transform(node["world"], v["position"]), native_world))
            # Compare actual native normal inverse-transpose (calculated directly
            # from native matrix cofactor) to SDK's world inverse-transpose.
            a,b,c = [r[:3] for r in node["world"][:3]]
            cof = [cross(b,c),cross(c,a),cross(a,b)]
            det = dot(a,cof[0])
            nn = normalized([dot(r,v["normal"])/det for r in cof])
            max_normal = max(max_normal, delta(nn, native_n))
            q = camera_inv.Transform(wp)
            expected_px = [W/2+H*lens.focalLength/lens.verticalAperture*q[0]/(-q[2]),
                           H/2-H*lens.focalLength/lens.verticalAperture*q[1]/(-q[2]),
                           -q[2]*scale]
            max_project = max(max_project, delta(camera_native(scene["camera"], native_world), expected_px))
            # Independent reference uses baked world points and world normals.
            # Source corner topology remains explicit; reflection winding flips.
            normal32 = [f32(q) for q in native_n]
            axis = [1,0,0] if abs(normal32[0]) < .8 else [0,1,0]
            tangent = [f32(v) for v in normalized(cross(normal32, axis))]+[1.]
            baked_vertices.append(dict(position=[f32(q) for q in native_world],
                                       normal=normal32, uv=uv, tangent=tangent))
            vi = source["indices"][i][ci%3]
            if vi in seen:
                assert seen[vi] == (point_index, list(n), uv), "cross-seam merge"
            seen[vi] = (point_index, list(n), uv)
            vs.append(dict(vertex_index=vi, world=native_world, normal=native_n, uv=uv, pixel=expected_px))
            checked += 1
        flip = x.GetDeterminant3() < 0
        triangles = [[i,i+2,i+1] if flip else [i,i+1,i+2] for i in range(0,len(indices),3)]
        baked["sources"][node["source"]]["stream"] = dict(vertices=baked_vertices, indices=triangles)
        baked["nodes"][ni]["world"] = [[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]
        rows.append(dict(source_path=entry["source_path"], corners=vs, flipped=flip))
    for ni, e in enumerate(result["provenance"]["lights"]):
        l = UsdLux.DistantLight.Get(stage, e["source_path"])
        x = cache.GetLocalToWorldTransform(l.GetPrim())
        expected_direction = native_vec(x.TransformDir(Gf.Vec3d(0,0,-1)).GetNormalized())
        expected_radiance = [float(c)*l.GetIntensityAttr().Get()*math.exp2(l.GetExposureAttr().Get()) for c in l.GetColorAttr().Get()]
        max_light = max(max_light, delta(expected_direction,scene["lights"][ni]["travel_direction"]),
                        delta(expected_radiance,scene["lights"][ni]["radiance"]))
    assert max_world < 2e-7 and max_normal < 2e-7 and max_project < 3e-5 and max_matrix < 1e-12 and max_light < 1e-12
    return dict(corners=checked,max_world=max_world,max_normal=max_normal,max_projection_px=max_project,
                max_matrix=max_matrix,max_light=max_light,meshes=rows), baked


def negative_fixtures(src, out):
    report = {}
    def invalid(name, edit, needle, layer_edit=False):
        path = out/(name+".usda")
        layer = Sdf.Layer.CreateAnonymous("fixture.usda")
        assert layer.ImportFromString(src.read_text())
        if layer_edit:
            edit(layer)
        else:
            edit(Usd.Stage.Open(layer, load=Usd.Stage.LoadNone))
        path.write_text(layer.ExportToString(), encoding="utf-8")
        before = sha(path)
        msg = convert_cli(path, out/(name+"-target.usda"), ok=False)
        assert needle in msg, (name,msg)
        assert sha(path) == before and not (out/(name+"-target.usda")).exists()
        report[name] = msg
    invalid("external-reference", lambda l: setattr(l.GetPrimAtPath(MESH).referenceList,"prependedItems",[Sdf.Reference("/do-not-resolve-foreign-source.usda")]), "references", True)
    invalid("external-payload", lambda l: setattr(l.GetPrimAtPath(MESH).payloadList,"prependedItems",[Sdf.Payload("/do-not-resolve-foreign-payload.usda")]), "payload", True)
    invalid("external-sublayer", lambda l: l.subLayerPaths.append("/do-not-open-foreign-sublayer.usda"), "external sublayers", True)
    invalid("asset-property", lambda l: Sdf.AttributeSpec(l.GetPrimAtPath(MATERIAL+"/StandardSurface"),"inputs:asset",Sdf.ValueTypeNames.Asset).SetInfo("default",Sdf.AssetPath("/do-not-open-image.exr")), "asset-valued", True)
    invalid("unknown-uncomposed-type", lambda l: setattr(l.GetPrimAtPath(MESH),"typeName","ExternalSchemaType"), "uncomposed prim type", True)
    invalid("unknown-uncomposed-api", lambda l: l.GetPrimAtPath(MESH).SetInfo("apiSchemas",Sdf.TokenListOp.CreateExplicit(["MaterialBindingAPI","SkelBindingAPI"])), "uncomposed applied", True)
    invalid("target-delete-list", lambda l: setattr(l.GetRelationshipAtPath(MESH+".material:binding").targetPathList,"deletedItems",[Sdf.Path("/Shot/Looks/Ceramic")]), "uncomposed target", True)
    invalid("animated", lambda s: UsdGeom.Xformable(s.GetPrimAtPath("/Shot/Layout")).GetOrderedXformOps()[0].Set(Gf.Vec3d(0.),1.), "timeSamples")
    invalid("quad", lambda s: UsdGeom.Mesh.Get(s,MESH).GetFaceVertexCountsAttr().Set([4,2]), "triangle topology")
    invalid("st-index", lambda s: UsdGeom.PrimvarsAPI(s.GetPrimAtPath(MESH)).GetPrimvar("st").SetIndices([0,1,2,999,2,3]), "indexed st")
    invalid("subdivision", lambda s: UsdGeom.Mesh.Get(s,MESH).GetSubdivisionSchemeAttr().Set("catmullClark"), "polygonal")
    invalid("opacity", lambda s: UsdShade.Shader.Get(s,MATERIAL+"/StandardSurface").GetInput("opacity").Set(.5), "non-neutral")
    invalid("unknown-shader", lambda s: UsdShade.Shader.Get(s,MATERIAL+"/StandardSurface").GetIdAttr().Set("OtherSurface"), "UsdPreviewSurface")
    invalid("colorSpace", lambda s: UsdShade.Shader.Get(s,MATERIAL+"/StandardSurface").GetInput("diffuseColor").GetAttr().SetColorSpace("sRGB"), "colorSpace")
    invalid("visibility", lambda s: UsdGeom.Imageable(s.GetPrimAtPath(MESH)).CreateVisibilityAttr("invisible"), "visibility")
    invalid("far-clip", lambda s: UsdGeom.Camera.Get(s,CAMERA).GetClippingRangeAttr().Set(Gf.Vec2f(.1,1.)), "far clip")
    invalid("off-axis", lambda s: UsdGeom.Camera.Get(s,CAMERA).CreateHorizontalApertureOffsetAttr(.1), "centered perspective")
    invalid("nonsquare-raster", lambda s: UsdRender.Settings.Get(s,"/Shot/Settings").GetPixelAspectRatioAttr().Set(1.2), "square pixels")
    invalid("light-angle", lambda s: UsdLux.DistantLight.Get(s,LIGHT).GetAngleAttr().Set(.5), "zero-angle")
    invalid("singular", lambda s: UsdGeom.Xformable(s.GetPrimAtPath("/Shot/Layout/Mirror")).GetOrderedXformOps()[2].Set(Gf.Vec3f(0.,1.,1.)), "singular")
    invalid("left-handed", lambda s: UsdGeom.Mesh.Get(s,MESH).GetOrientationAttr().Set("leftHanded"), "right-handed")
    report["wrong-sha"] = convert_cli(src,out/"wrong-sha-target.usda",digest="0"*64,ok=False)
    oversized=out/"oversized.usda"
    with oversized.open("wb") as f:
        f.truncate(importer.MAX_BYTES+1)
    report["oversized-source"]=convert_cli(oversized,out/"oversized-target.usda",digest="0"*64,ok=False)
    assert "byte budget" in report["oversized-source"]
    oversized.unlink()
    # No destination write by this bridge; already occupied target refused.
    occupied = out/"occupied.usda"
    occupied.write_bytes(b"existing")
    report["occupied-target"] = convert_cli(src,occupied,ok=False)
    assert occupied.read_bytes() == b"existing"
    if os.name != "nt":
        symlink = out/"symlink.usda"
        symlink.symlink_to(src)
        report["source-symlink"] = convert_cli(symlink,out/"symlink-target.usda",ok=False)
        fifo = out/"source-fifo.usda"
        os.mkfifo(fifo)
        report["source-fifo"] = convert_cli(fifo,out/"fifo-target.usda",digest="0"*64,ok=False)
        fifo.unlink()
    # Private snapshot complete -> mutate original same size and restore mtime
    # before final source admission. The production CLI must not emit JSON.
    late = out/"same-stat-late.usda"
    late.write_bytes(src.read_bytes())
    prior = late.stat()
    reviewed = sha(late)
    original = importer.convert_stage
    def mutate(*args, **kwargs):
        result = original(*args, **kwargs)
        raw = late.read_bytes()
        assert raw.count(b"Alloy") >= 2
        late.write_bytes(raw.replace(b"Alloy",b"Other"))
        os.utime(late, ns=(prior.st_atime_ns,prior.st_mtime_ns))
        assert late.stat().st_size == prior.st_size and late.stat().st_mtime_ns == prior.st_mtime_ns
        return result
    try:
        importer.convert_stage = mutate
        try:
            importer.convert(late,reviewed,METERS,out/"late-target.usda",0,100.)
            raise AssertionError("late source mutation accepted")
        except importer.Unsupported as e:
            assert "SHA256 mismatch" in str(e) or "changed" in str(e)
            report["same-stat-late-source"] = str(e)
    finally:
        importer.convert_stage = original
    return report


def optional_native(exe, out, imported, baked, edited):
    import numpy as np
    import OpenEXR as exr
    sys.path.insert(0, str(ROOT/"examples"))
    from mcp_client import Kimo
    def render(k,name,scene):
        path=out/(name+".exr")
        result=k.call("render_scene3d_linear_beauty",scene=scene,width=W,height=H,path=str(path),
                      gamut_id=0,reference_white_nits=100,options=dict(ambient_irradiance=[.16,.19,.22],pixel_grid=2))
        with exr.File(str(path),separate_channels=True) as f:
            assert f.header()["kimoAlphaMode"]=="associated"
            c=f.channels()
            p=np.stack([c[ch].pixels.copy() for ch in "RGBA"],axis=-1)
        assert np.isfinite(p).all()
        return p,result
    with Kimo(exe=str(exe),timeout=180.) as k:
        a,stats=render(k,"imported-native",imported["export_args"]["scene"])
        b,_=render(k,"independent-sdk-world-reference",baked)
        e,_=render(k,"edited-native",edited["export_args"]["scene"])
        # Existing native exporter receives the unchanged ordinary editable
        # descriptor; SDK test this re-export separately when requested.
        k.call("export_scene3d_usda",**imported["export_args"])
    sdk_stage=Usd.Stage.Open(imported["export_args"]["path"],load=Usd.Stage.LoadNone)
    assert sdk_stage and not sdk_stage.GetCompositionErrors()
    proxies=[p for p in Usd.PrimRange.Stage(sdk_stage,Usd.TraverseInstanceProxies()) if p.IsA(UsdGeom.Mesh)]
    materials=[p for p in sdk_stage.Traverse() if p.IsA(UsdShade.Material)]
    lights=[p for p in sdk_stage.Traverse() if p.IsA(UsdLux.DistantLight)]
    assert len(proxies)==len(materials)==len(lights)==2
    for p in proxies:
        assert p.IsInstanceProxy() and len(UsdGeom.Mesh(p).GetFaceVertexCountsAttr().Get())==2
        assert UsdShade.MaterialBindingAPI(p).ComputeBoundMaterial()[0]
    max_error=float(np.max(np.abs(a.astype(float)-b.astype(float))))
    assert np.array_equal(a[...,3],b[...,3]) and max_error < 4e-5
    changed=int(np.any(a.view("u4")!=e.view("u4"),axis=-1).sum())
    assert changed>100 and (a[...,3]>0).sum()>100
    return dict(binary_sha256=sha(exe),exr_sdk=exr.__version__,
                independent_max_abs=max_error,exact_alpha_pixels=int(a[...,3].size),
                edited_frame_pixels=changed,covered_pixels=int((a[...,3]>0).sum()),render_stats=stats["stats"],
                sdk_reopened_native_export=dict(proxy_meshes=len(proxies),materials=len(materials),lights=len(lights)))


def run(out,exe=None):
    out.mkdir(parents=True,exist_ok=False)
    src=out/"foreign-standard.usda";create_fixture(src)
    orig=convert_cli(src,out/"native-reexport.usda")
    proof,baked=independent_oracle(src,orig)
    edited_src=out/"foreign-standard-edited.usda";create_fixture(edited_src,edited=True)
    edited=convert_cli(edited_src,out/"native-edited-reexport.usda")
    edited_proof,_=independent_oracle(edited_src,edited)
    assert edited["export_args"]["ids"]==orig["export_args"]["ids"]
    assert edited["export_args"]["scene"]["materials"]!=orig["export_args"]["scene"]["materials"]
    assert edited["export_args"]["scene"]["nodes"]!=orig["export_args"]["scene"]["nodes"]
    assert edited["export_args"]["scene"]["lights"]!=orig["export_args"]["scene"]["lights"]
    assert orig["provenance"]["meshes"][0]["split_vertices"]==5
    assert orig["provenance"]["meshes"][1]["split_vertices"]==4
    assert proof["meshes"][1]["flipped"]
    negatives=negative_fixtures(src,out)
    for name,obj in [("imported",orig),("edited-imported",edited),("oracle",proof),("baked-reference",baked)]:
        (out/(name+".json")).write_text(json.dumps(obj,indent=2)+"\n")
    report=dict(sdk=list(Usd.GetVersion()),source_sha256=sha(src),edited_source_sha256=sha(edited_src),
                standard_foreign_without_kimo_metadata=True,oracle={k:v for k,v in proof.items() if k!="meshes"},
                edited_oracle={k:v for k,v in edited_proof.items() if k!="meshes"},stable_ids_after_edits=True,refused=negatives)
    if exe:
        report["native"]=optional_native(exe,out,orig,baked,edited)
    (out/"proof.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))


if __name__=="__main__":
    a=argparse.ArgumentParser()
    a.add_argument("--out",type=Path,required=True)
    a.add_argument("--exe",type=Path)
    args=a.parse_args()
    run(args.out.resolve(),args.exe.resolve() if args.exe else None)

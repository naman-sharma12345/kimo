"""Independent OpenUSD SDK proof for the static CGI scene export.
Run via KIMO_OPENUSD_PYTHON and the scene_usda Rust integration test; no SDK at runtime.
"""
import json
from pathlib import Path
import sys

from pxr import Gf, Usd, UsdGeom, UsdLux, UsdRender, UsdShade


def vec(kimo, s=1):
    return Gf.Vec3d(kimo[0] * s, -kimo[1] * s, -kimo[2] * s)


def close(a, b, tol):
    assert max(abs(x - y) for x, y in zip(a, b)) <= tol, (a, b, tol)


def check(stage, refs, root, mpu):
    scale = .025/mpu
    assert not stage.GetCompositionErrors()
    paths = [root + "/Objects/n_Boom", root + "/Objects/n_Boom/n_Hero",
             root + "/Objects/n_Boom/n_Hero/n_Crate"]
    cache = UsdGeom.XformCache()
    lens = UsdGeom.Camera(stage.GetPrimAtPath(root + "/Camera")).GetCamera()
    settings = UsdRender.Settings(stage.GetPrimAtPath(root + "/Render/Settings"))
    assert settings.GetCameraRel().GetTargets()[0].pathString == root + "/Camera"
    assert settings.GetResolutionAttr().Get() == (2048, 858)
    close([lens.clippingRange.min, lens.clippingRange.max], [.15*scale, 200*scale], 1e-6)
    close([lens.verticalAperture, lens.focalLength], [25*.01/mpu, 30*.01/mpu], 1e-6)
    view = lens.transform.GetInverse()
    max_pos = max_px = max_normal = 0.0
    prototypes = []
    for path, ref, material, color, rough, metal, sided in zip(
            paths, refs, ["Cyan", "Magenta", "Metal"],
            [[.25,.5,.75],[.7,.05,.4],[1,.7,.1]], [.42,.67,.3], [.3,.05,1], [False,False,True]):
        node = stage.GetPrimAtPath(path)
        assert node.GetAttribute("kimo:nodeId").Get() == path.split("/")[-1][2:]
        inst = stage.GetPrimAtPath(path + "/Asset")
        assert inst.IsInstance()
        prototypes.append(inst.GetPrototype().GetPath())
        prim = stage.GetPrimAtPath(path + "/Asset/Mesh")
        assert prim.IsInstanceProxy()
        mesh = UsdGeom.Mesh(prim)
        nverts = len(ref["vertices"])
        topo = list(mesh.GetFaceVertexIndicesAttr().Get())
        assert topo == [i for tri in ref["indices"] for i in tri]
        assert list(mesh.GetFaceVertexCountsAttr().Get()) == [3] * len(ref["indices"])
        assert mesh.GetSubdivisionSchemeAttr().Get() == "none"
        assert mesh.GetOrientationAttr().Get() == "rightHanded"
        assert mesh.GetDoubleSidedAttr().Get() == sided
        assert mesh.GetNormalsInterpolation() == "vertex"
        binding = UsdShade.MaterialBindingAPI(prim).ComputeBoundMaterial()[0]
        assert binding.GetPath().pathString == root + "/Looks/" + material
        shader = binding.ComputeSurfaceSource()[0]
        assert shader.GetIdAttr().Get() == "UsdPreviewSurface"
        close(shader.GetInput("diffuseColor").Get(), color, 1e-6)
        close([shader.GetInput("roughness").Get(), shader.GetInput("metallic").Get()], [rough, metal], 1e-6)
        points = mesh.GetPointsAttr().Get()
        assert len(points) == nverts
        lo, hi = mesh.GetExtentAttr().Get()
        close(lo, [min(p[j] for p in points) for j in range(3)], 1e-6)
        close(hi, [max(p[j] for p in points) for j in range(3)], 1e-6)
        normals = mesh.GetNormalsAttr().Get()
        uv = UsdGeom.PrimvarsAPI(prim).GetPrimvar("st")
        tans = UsdGeom.PrimvarsAPI(prim).GetPrimvar("kimo:tangent")
        assert uv.GetInterpolation() == tans.GetInterpolation() == "vertex"
        st, tangents = uv.Get(), tans.Get()
        mat = cache.GetLocalToWorldTransform(prim)
        # Probe full affine columns as well as the coplanar triangle vertices.
        k = ref["world_matrix"]
        b = (1, -1, -1)
        for row in range(4):
            for col in range(4):
                expected = (k[col][row] * b[row] * b[col] if row < 3 and col < 3
                            else (k[col][3] * b[col] * scale if row == 3 and col < 3 else k[col][row]))
                assert abs(mat[row][col] - expected) < 1e-10
        nmat = mat.GetInverse().GetTranspose()
        for i, v in enumerate(ref["vertices"]):
            w = mat.Transform(Gf.Vec3d(points[i]))
            n = nmat.TransformDir(Gf.Vec3d(normals[i])).GetNormalized()
            max_pos = max(max_pos, (w - vec(v["world"], scale)).GetLength())
            max_normal = max(max_normal, (n - vec(v["normal"])).GetLength())
            close(v["uv"], st[i], 1e-7)
            tang = v["local_tangent"]
            close(tangents[i], [tang[0], -tang[1], -tang[2], tang[3]], 1e-7)
            q = view.Transform(w)
            px = [1024 + 2048*lens.focalLength/lens.horizontalAperture * q[0]/-q[2],
                  429 - 858*lens.focalLength/lens.verticalAperture * q[1]/-q[2]]
            max_px = max(max_px, *(abs(px[j] - v["pixel"][j]) for j in range(2)))
    assert prototypes[0] == prototypes[1] and prototypes[0] != prototypes[2]
    k = UsdLux.DistantLight(stage.GetPrimAtPath(root + "/Lights/Key"))
    assert k.GetAngleAttr().Get() == 0 and k.GetNormalizeAttr().Get()
    direction = cache.GetLocalToWorldTransform(k.GetPrim()).TransformDir(Gf.Vec3d(0,0,-1))
    close(direction, vec([1,2,-3]).GetNormalized(), 1e-12)
    close([v*k.GetIntensityAttr().Get() for v in k.GetColorAttr().Get()], [8,4,2], 1e-6)
    assert max_pos < 4e-6 and max_normal < 2e-7 and max_px < .0002, (max_pos, max_normal, max_px)
    return max_pos, max_normal, max_px


def main():
    src, oracle, reorder, metric = map(Path, sys.argv[1:])
    refs = json.loads(oracle.read_text())
    for path, mpu in [(src, .01), (reorder, .01), (metric, 1.0)]:
        s = Usd.Stage.Open(str(path))
        assert s.GetDefaultPrim().GetPath().pathString == "/World"
        assert s.GetMetadata("renderSettingsPrimPath") == "/World/Render/Settings"
        assert UsdGeom.GetStageMetersPerUnit(s) == mpu and UsdGeom.GetStageUpAxis(s) == "Y"
        stats = check(s, refs, "/World", mpu)
        # Validate that authoring in the absolute layer namespace hasn't broken
        # material targets or nested class geometry when another shot references it.
        shot = Usd.Stage.CreateInMemory()
        UsdGeom.SetStageMetersPerUnit(shot, mpu)
        shot.DefinePrim("/Shot").GetReferences().AddReference(str(path))
        check(shot, refs, "/Shot", mpu)
    # Crate round trip in a genuinely different USD encoding.
    usdc = str(src.with_suffix(".usdc"))
    assert s.GetRootLayer().Export(usdc)
    check(Usd.Stage.Open(usdc), refs, "/World", mpu)
    print("OpenUSD", Usd.GetVersion(), "scene/relocated/reordered/metric/crate ok; max errors",
          dict(zip(["stage_position", "world_unit_normal", "pixel"], stats)))


if __name__ == "__main__":
    main()

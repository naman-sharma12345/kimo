"""Independent SDK numerical readback of native animated Kimo UsdSkel output."""

import json
import sys
from pathlib import Path

from pxr import Gf, Usd, UsdGeom, UsdShade, UsdSkel, Vt


def basis(v, scale=1):
    return Gf.Vec3d(v[0] * scale, -v[1] * scale, -v[2] * scale)


def check(stage, root, refs):
    assert not stage.GetCompositionErrors()
    cache = UsdGeom.XformCache()
    max_local = max_world = max_norm = 0.0
    paths = [
        root + "/Objects/n_A/Asset",
        root + "/Objects/n_A/n_B/Asset",
        root + "/Objects/n_C/Asset",
    ]
    for i, path in enumerate(paths):
        prim = stage.GetPrimAtPath(path)
        skelroot = UsdSkel.Root(prim)
        assert skelroot and not prim.IsInstance()
        scache = UsdSkel.Cache()
        assert scache.Populate(skelroot, Usd.PrimDefaultPredicate)
        skeleton = UsdSkel.Skeleton(prim.GetChild("Skeleton"))
        mesh = UsdGeom.Mesh(prim.GetChild("Mesh"))
        q = scache.GetSkelQuery(skeleton)
        skin = scache.GetSkinningQuery(mesh.GetPrim())
        assert q and skin
        assert list(q.GetJointOrder()) == ["shoulder", "shoulder/elbow"]
        assert skin.GetNumInfluencesPerComponent() == 2
        method = "dualQuaternion" if i < 2 else "classicLinear"
        assert skin.GetSkinningMethod() == method
        mat = UsdShade.MaterialBindingAPI(mesh.GetPrim()).ComputeBoundMaterial()[0]
        assert mat.GetPath().pathString == root + "/Looks/" + (
            "Warm" if i < 2 else "Cool"
        )
        assert mesh.GetDoubleSidedAttr().Get() == (i == 2)
        # Bind/rest matrix local elbow translation is the known physical 5 stage units.
        assert (
            skeleton.GetRestTransformsAttr().Get()[1].ExtractTranslation()
            - Gf.Vec3d(5, 0, 0)
        ).GetLength() < 1e-12
        assert skin.GetGeomBindTransform() == Gf.Matrix4d(1)
        anim = UsdSkel.Animation(prim.GetChild("Animation"))
        times = anim.GetRotationsAttr().GetTimeSamples()
        expected = [
            1001 + (v - 0.125) * 24000 / 1001 for v in [0.125, 0.75, 1.375, 1.875]
        ]
        assert (
            len(times) == 4 and max(abs(a - b) for a, b in zip(times, expected)) < 1e-10
        )
        # The SkelRoot bound must enclose actual skinned surfaces, not just
        # its skeleton/bind pose. Probe dense off-key samples using Pixar's
        # BBoxCache plus its skin evaluator (no native bound oracle).
        assert skelroot.GetExtentAttr().HasAuthoredValueOpinion()
        for k in range(33):
            t = times[0] + (times[-1] - times[0]) * k / 32
            points = Vt.Vec3fArray(mesh.GetPointsAttr().Get())
            assert skin.ComputeSkinnedPoints(q.ComputeSkinningTransforms(t), points, t)
            bound = UsdGeom.BBoxCache(t, ["default"]).ComputeLocalBound(prim).ComputeAlignedRange()
            actual = Gf.Range3d()
            for p in points:
                actual.UnionWith(Gf.Vec3d(p))
            assert bound.Contains(actual), (prim.GetPath(), t, bound, actual)
        for ref in refs:
            t = ref["code"]
            ref = ref["draws"][i]
            xf = q.ComputeSkinningTransforms(t)
            points = Vt.Vec3fArray(mesh.GetPointsAttr().Get())
            assert skin.ComputeSkinnedPoints(xf, points, t)
            world = cache.GetLocalToWorldTransform(mesh.GetPrim())
            for a, b, w in zip(points, ref["local"], ref["world"]):
                a = Gf.Vec3d(a)
                max_local = max(max_local, (a - basis(b, 2.5)).GetLength())
                max_world = max(
                    max_world, (world.Transform(a) - basis(w, 2.5)).GetLength()
                )
            if i < 2:
                normals = Vt.Vec3fArray(mesh.GetNormalsAttr().Get())
                # Python binding exposes SkinNormals rather than SkinningQuery.ComputeSkinnedNormals.
                ix, wt = skin.ComputeJointInfluences(t)
                mats = Vt.Matrix3dArray([m.ExtractRotationMatrix() for m in xf])
                assert UsdSkel.SkinNormals(
                    method, Gf.Matrix3d(1), mats, ix, wt, 2, normals
                )
                for a, b in zip(normals, ref["normals"]):
                    max_norm = max(
                        max_norm, (Gf.Vec3d(a).GetNormalized() - basis(b)).GetLength()
                    )
    assert max_local < 4e-6 and max_world < 8e-6 and max_norm < 2e-6, (
        max_local,
        max_world,
        max_norm,
    )
    return max_local, max_world, max_norm


def prove_local_animation_edit(stage, ref):
    # Editing one placed animation override changes that rig without changing
    # the second placed reference to the original library rig.
    paths = ["/World/Objects/n_A/Asset", "/World/Objects/n_A/n_B/Asset"]

    def points(path):
        r = UsdSkel.Root(stage.GetPrimAtPath(path))
        cache = UsdSkel.Cache()
        assert cache.Populate(r, Usd.PrimDefaultPredicate)
        q = cache.GetSkelQuery(UsdSkel.Skeleton(r.GetPrim().GetChild("Skeleton")))
        mesh = UsdGeom.Mesh(r.GetPrim().GetChild("Mesh"))
        skin = cache.GetSkinningQuery(mesh.GetPrim())
        p = Vt.Vec3fArray(mesh.GetPointsAttr().Get())
        assert skin.ComputeSkinnedPoints(
            q.ComputeSkinningTransforms(ref["code"]), p, ref["code"]
        )
        return p

    before_a, before_b = map(points, paths)
    anim = UsdSkel.Animation(stage.GetPrimAtPath(paths[0] + "/Animation"))
    key = anim.GetRotationsAttr().Get(ref["code"])
    key[1] = Gf.Quatf(1, 0, 0, 0)
    assert anim.GetRotationsAttr().Set(key, ref["code"])
    a, b = map(points, paths)
    assert (a[272] - before_a[272]).GetLength() > 0.1, (
        "edited native skeleton must move the endpoint"
    )
    assert b == before_b, (
        "independent placed reference must retain original source animation"
    )


def main():
    path, oracle = map(Path, sys.argv[1:])
    refs = json.loads(oracle.read_text())
    stage = Usd.Stage.Open(str(path))
    assert (
        UsdGeom.GetStageUpAxis(stage) == "Y"
        and UsdGeom.GetStageMetersPerUnit(stage) == 0.01
    )
    assert stage.GetTimeCodesPerSecond() == 24000 / 1001
    errors = check(stage, "/World", refs)
    shot = Usd.Stage.CreateInMemory()
    UsdGeom.SetStageMetersPerUnit(shot, 0.01)
    shot.SetTimeCodesPerSecond(24000 / 1001)
    shot.DefinePrim("/Shot").GetReferences().AddReference(str(path))
    check(shot, "/Shot", refs)
    crate = str(path.with_suffix(".usdc"))
    assert stage.GetRootLayer().Export(crate)
    check(Usd.Stage.Open(crate), "/World", refs)
    prove_local_animation_edit(stage, refs[-1])
    print(
        "OpenUSD",
        Usd.GetVersion(),
        "live rigs: local/world/DQ unit normal max errors",
        errors,
        "; 7 pose times + 33 bound times, 3 rigs, relocated and USDC passed",
    )


if __name__ == "__main__":
    main()

"""SDK half-turn interpolation regression: skinned points, not text parsing."""
import json
import sys
from pathlib import Path

from pxr import Gf, Usd, UsdGeom, UsdSkel, Vt

stage_path, oracle_path = map(Path, sys.argv[1:])
stage = Usd.Stage.Open(str(stage_path))
root = UsdSkel.Root(stage.GetPrimAtPath("/World/Objects/n_A/Asset"))
anim = UsdSkel.Animation(root.GetPrim().GetChild("Animation"))
assert anim.GetRotationsAttr().GetTimeSamples() == [0.0, 1.0, 2.0]
cache = UsdSkel.Cache()
assert cache.Populate(root, Usd.PrimDefaultPredicate)
q = cache.GetSkelQuery(UsdSkel.Skeleton(root.GetPrim().GetChild("Skeleton")))
mesh = UsdGeom.Mesh(root.GetPrim().GetChild("Mesh"))
skin = cache.GetSkinningQuery(mesh.GetPrim())
assert root.GetExtentAttr().HasAuthoredValueOpinion()
max_error = 0.0
for ref in json.loads(oracle_path.read_text()):
    t = ref["code"]
    points = Vt.Vec3fArray(mesh.GetPointsAttr().Get())
    assert skin.ComputeSkinnedPoints(q.ComputeSkinningTransforms(t), points, t)
    bound = UsdGeom.BBoxCache(t, ["default"]).ComputeLocalBound(root.GetPrim()).ComputeAlignedRange()
    actual = Gf.Range3d()
    for p in points:
        actual.UnionWith(Gf.Vec3d(p))
    assert bound.Contains(actual), (t, bound, actual)
    for a, (x, y, z) in zip(points, ref["points"]):
        want = Gf.Vec3d(x, -y, -z) * 2.5
        max_error = max(max_error, (Gf.Vec3d(a) - want).GetLength())
assert max_error < 5e-6, max_error
print("OpenUSD near-half-turn guard, 9 times max point error", max_error)

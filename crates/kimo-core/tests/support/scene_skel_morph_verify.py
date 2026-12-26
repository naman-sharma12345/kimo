"""Actual Pixar UsdSkel blendshape + skeletal evaluation, native vertex oracle."""
import json
import sys
from pathlib import Path
from pxr import Gf, Usd, UsdGeom, UsdSkel, Vt

stage_path, oracle = map(Path, sys.argv[1:])
refs = json.loads(oracle.read_text())
stage = Usd.Stage.Open(str(stage_path))
assert not stage.GetCompositionErrors()
paths = ["/World/Objects/n_A/Asset", "/World/Objects/n_A/n_B/Asset", "/World/Objects/n_C/Asset"]

def evaluate(root, t):
    cache=UsdSkel.Cache()
    assert cache.Populate(UsdSkel.Root(root),Usd.PrimDefaultPredicate)
    q=cache.GetSkelQuery(UsdSkel.Skeleton(root.GetChild("Skeleton")))
    mesh=UsdGeom.Mesh(root.GetChild("Mesh"))
    skin=cache.GetSkinningQuery(mesh.GetPrim())
    assert skin.HasBlendShapes()
    assert list(skin.GetBlendShapeOrder()) == ["ABulge", "ZLift"]
    anim=q.GetAnimQuery()
    assert list(anim.GetBlendShapeOrder()) == ["ABulge", "ZLift"]
    query=UsdSkel.BlendShapeQuery(UsdSkel.BindingAPI(mesh.GetPrim()))
    assert query.GetNumBlendShapes()==2 and query.GetNumSubShapes()==4
    weights=anim.ComputeBlendShapeWeights(t)
    points=Vt.Vec3fArray(mesh.GetPointsAttr().Get())
    assert query.ComputeDeformedPoints(*query.ComputeSubShapeWeights(weights),query.ComputeBlendShapePointIndices(),query.ComputeSubShapePointOffsets(),points)
    xf=q.ComputeSkinningTransforms(t)
    assert skin.ComputeSkinnedPoints(xf,points,t)
    normals=Vt.Vec3fArray(mesh.GetNormalsAttr().Get())
    for k in range(2):
        shape=query.GetBlendShape(k)
        indices=shape.GetPointIndicesAttr().Get()
        offsets=shape.GetNormalOffsetsAttr().Get()
        tangent=shape.GetPrim().GetAttribute("kimo:tangentOffsets").Get()
        assert len(indices) == len(offsets) == len(tangent)
        for i,n,tan in zip(indices,offsets,tangent):
            assert tan.GetLength()>0
            normals[i] += n * weights[k]
    # DQ evaluator applies standard rigid normal transport. LBS normal
    # blending can differ from Kimo's inverse transpose, deliberately not claimed.
    if skin.GetSkinningMethod()=="dualQuaternion":
        ix,wt=skin.ComputeJointInfluences(t)
        mats=Vt.Matrix3dArray([m.ExtractRotationMatrix() for m in xf])
        assert UsdSkel.SkinNormals("dualQuaternion",Gf.Matrix3d(1),mats,ix,wt,2,normals)
    else: normals=None
    return points,normals

max_e=max_n=0.
for i,path in enumerate(paths):
    r=stage.GetPrimAtPath(path)
    for ref in refs:
        t=ref["code"]
        p,n=evaluate(r,t)
        bound=UsdGeom.BBoxCache(t,["default"]).ComputeLocalBound(r).ComputeAlignedRange()
        for v,(x,y,z) in zip(p,ref["draws"][i]["local"]):
            assert bound.Contains(Gf.Vec3d(v))
            max_e=max(max_e,(Gf.Vec3d(v)-Gf.Vec3d(x,-y,-z)*2.5).GetLength())
        if n is not None:
            for v,(x,y,z) in zip(n,ref["draws"][i]["normal"]):
                max_n=max(max_n,(Gf.Vec3d(v).GetNormalized()-Gf.Vec3d(x,-y,-z)).GetLength())
assert max_e < 7e-6 and max_n < 2e-6,(max_e,max_n)
# Real placed-shape animation override must leave the second reference intact.
t=refs[-1]["code"]
r0,r1=map(stage.GetPrimAtPath,paths[:2]);before0,_=evaluate(r0,t);before1,_=evaluate(r1,t)
anim=UsdSkel.Animation(r0.GetChild("Animation"));assert anim.GetBlendShapeWeightsAttr().Set(Vt.FloatArray([0.,0.]),t)
after0,_=evaluate(r0,t);after1,_=evaluate(r1,t)
assert (before0[272]-after0[272]).GetLength()>0.2 and before1==after1
print("OpenUSD sparse blendshapes + joint motion, 3 placed rigs, 10 times; max point / DQ normal errors",max_e,max_n)

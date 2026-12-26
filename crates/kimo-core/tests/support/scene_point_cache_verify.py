"""Native point-cache roundtrip through Pixar's actual USD mesh APIs."""
import json
import sys
from pathlib import Path
from pxr import Gf, Usd, UsdGeom, UsdShade

path, oracle = map(Path, sys.argv[1:])
refs = json.loads(oracle.read_text())
codes = [r["code"] for r in refs]

def basis(p, scale=1.):
    return Gf.Vec3d(p[0]*scale,-p[1]*scale,-p[2]*scale)

def bounds(points):
    b=Gf.Range3d()
    for p in points:b.UnionWith(Gf.Vec3d(p))
    return b

def check(stage,root):
    assert not stage.GetCompositionErrors()
    paths=[root+"/Objects/n_A/Asset/Mesh",root+"/Objects/n_A/n_B/Asset/Mesh",root+"/Objects/n_C/Asset/Mesh",root+"/Objects/n_D/Asset/Mesh"]
    meshes=[UsdGeom.Mesh(stage.GetPrimAtPath(p)) for p in paths]
    assert all(m.GetPrim().IsInstanceProxy() for m in meshes)
    assert meshes[0].GetPrim().GetPrimInPrototype()==meshes[1].GetPrim().GetPrimInPrototype()
    max_p=max_n=max_t=max_w=0.
    for i,m in enumerate(meshes):
        tangent=UsdGeom.PrimvarsAPI(m.GetPrim()).GetPrimvar("kimo:tangent")
        uv=UsdGeom.PrimvarsAPI(m.GetPrim()).GetPrimvar("st")
        dynamic=i<3
        for attr in [m.GetPointsAttr(),m.GetNormalsAttr(),m.GetExtentAttr(),tangent.GetAttr()]:
            got=attr.GetTimeSamples()
            assert (len(got)==len(codes) and all(abs(x-y)<1e-10 for x,y in zip(got,codes))) if dynamic else len(got)==0
        assert m.GetFaceVertexIndicesAttr().GetNumTimeSamples()==0 and uv.GetAttr().GetNumTimeSamples()==0
        assert m.GetNormalsInterpolation()=="vertex" and tangent.GetInterpolation()=="vertex" and uv.GetInterpolation()=="vertex"
        assert list(m.GetFaceVertexIndicesAttr().Get())==[j for tri in refs[0]["draws"][i]["indices"] for j in tri]
        assert all(c==3 for c in m.GetFaceVertexCountsAttr().Get())
        assert m.GetPointsAttr().Get()==m.GetPointsAttr().Get(codes[0])
        mat=UsdShade.MaterialBindingAPI(m.GetPrim()).ComputeBoundMaterial()[0]
        assert mat.GetPath().pathString==root+"/Looks/"+("Warm" if i<2 else "Cool")
        for ref in refs:
            t=ref["code"];d=ref["draws"][i]
            points=m.GetPointsAttr().Get(t);normals=m.GetNormalsAttr().Get(t);tan=tangent.Get(t)
            assert len(points)==len(d["local"])==len(normals)==len(tan)
            exact=bounds(points);ext=m.GetExtentAttr().Get(t)
            assert Gf.Vec3d(ext[0])==exact.GetMin() and Gf.Vec3d(ext[1])==exact.GetMax(),(i,t,ext,exact)
            box=UsdGeom.BBoxCache(t,["default"]).ComputeLocalBound(m.GetPrim()).ComputeAlignedRange()
            assert box.Contains(exact)
            world=UsdGeom.XformCache(t).GetLocalToWorldTransform(m.GetPrim())
            for p,n,ta,uvv,wantp,wantn,wantt,wantuv,wantworld in zip(points,normals,tan,uv.Get(),d["local"],d["normal"],d["tangent"],d["uv"],d["world"]):
                max_p=max(max_p,(Gf.Vec3d(p)-basis(wantp,2.5)).GetLength())
                max_n=max(max_n,(Gf.Vec3d(n)-basis(wantn)).GetLength())
                max_t=max(max_t,(Gf.Vec3d(ta[0],ta[1],ta[2])-basis(wantt)).GetLength())
                assert ta[3]==wantt[3] and (Gf.Vec2d(uvv)-Gf.Vec2d(*wantuv)).GetLength()<1e-7
                max_w=max(max_w,(world.Transform(Gf.Vec3d(p))-basis(wantworld,2.5)).GetLength())
        if dynamic:
            assert m.GetPointsAttr().Get(codes[0])!=m.GetPointsAttr().Get(codes[-1])
            # USD linear interpolation is a cache policy, not a claim of
            # native continuous skin/morph fidelity. Both mesh and extent are
            # sampled so interpolated bounds enclose interpolated vertices.
            for a,b in zip(codes,codes[1:]):
                t=(a+b)*0.5;pa=m.GetPointsAttr().Get(a);pb=m.GetPointsAttr().Get(b);pm=m.GetPointsAttr().Get(t)
                for x,y,z in zip(pa,pb,pm):assert (Gf.Vec3d(z)-(Gf.Vec3d(x)+Gf.Vec3d(y))*0.5).GetLength()<4e-6
                extent=m.GetExtentAttr().Get(t);range_=Gf.Range3d(Gf.Vec3d(extent[0]),Gf.Vec3d(extent[1]))
                # USD interpolates both arrays in float precision; permit a
                # tiny last-bit difference in bounds due to float interpolation.
                box=bounds(pm);assert all(box.GetMin()[j]>=range_.GetMin()[j]-2e-6 and box.GetMax()[j]<=range_.GetMax()[j]+2e-6 for j in range(3))
    assert max_p<3e-6 and max_n<1e-6 and max_t<1e-6 and max_w<8e-6,(max_p,max_n,max_t,max_w)
    return max_p,max_n,max_t,max_w

s=Usd.Stage.Open(str(path));assert s.GetStartTimeCode()==codes[0] and abs(s.GetEndTimeCode()-codes[-1])<1e-10
assert UsdGeom.GetStageMetersPerUnit(s)==0.01 and UsdGeom.GetStageUpAxis(s)=="Y"
error=check(s,"/World")
shot=Usd.Stage.CreateInMemory();UsdGeom.SetStageMetersPerUnit(shot,0.01);shot.SetTimeCodesPerSecond(s.GetTimeCodesPerSecond());shot.DefinePrim("/Shot").GetReferences().AddReference(str(path));check(shot,"/Shot")
crate=path.with_suffix(".usdc");assert s.GetRootLayer().Export(str(crate));check(Usd.Stage.Open(str(crate)),"/World")
print("OpenUSD native DQ + affine LBS + morph point cache, 8 times, 3 placed caches and one static asset, max local/normal/tangent/world errors",error,"; relocated and USDC verified")

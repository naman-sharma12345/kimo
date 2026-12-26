"""Make genuine composed USD edits and unsupported variants for the return-path test."""

import importlib.util
import sys
from pathlib import Path

from pxr import Gf, Sdf, Usd, UsdGeom, UsdShade

sys.dont_write_bytecode = True
path, tool = map(Path, sys.argv[1:])
spec = importlib.util.spec_from_file_location("kimo_scene_bridge", tool)
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)
stage = Usd.Stage.Open(str(path))
key = stage.GetPrimAtPath("/World/Lights/Key")
key.GetAttribute("inputs:intensity").Set(4)
parent = stage.GetPrimAtPath("/World/Objects/n_Boom")
local = parent.GetAttribute("xformOp:transform").Get()
local.SetTranslateOnly(local.ExtractTranslation() + Gf.Vec3d(5, 0, 0))
parent.GetAttribute("xformOp:transform").Set(local)
shape = UsdGeom.Mesh(stage.GetPrimAtPath("/_Library/Meshes/PlateGeo"))
pts = shape.GetPointsAttr().Get()
pts[1] = Gf.Vec3f(7.5, 0, 0)
shape.GetPointsAttr().Set(pts)
# Bounds are derived, not authoritative. Keep them correct in the edited stage too.
shape.GetExtentAttr().Set(UsdGeom.PointBased.ComputeExtent(pts))
mat = UsdShade.Shader(stage.GetPrimAtPath("/World/Looks/Cyan/Surface"))
mat.GetInput("roughness").Set(0.75)
ok = path.parent / "artist.usda"
stage.GetRootLayer().Export(str(ok))
# Not only a happy-path decoder: unknown/ambiguous authoring is refused.
for name, edit in [
    ("texture_graph", lambda s: UsdShade.Shader.Define(s, "/World/Looks/Cyan/Texture")),
    (
        "clearcoat",
        lambda s: (
            UsdShade.Shader(s.GetPrimAtPath("/World/Looks/Cyan/Surface"))
            .CreateInput("clearcoat", Sdf.ValueTypeNames.Float)
            .Set(0.5)
        ),
    ),
    (
        "animated",
        lambda s: (
            s.GetPrimAtPath("/World/Camera").GetAttribute("focalLength").Set(50, 1)
        ),
    ),
    (
        "visibility",
        lambda s: UsdGeom.Imageable(
            s.GetPrimAtPath("/World/Objects/n_Boom")
        ).CreateVisibilityAttr("invisible"),
    ),
    (
        "offaxis",
        lambda s: UsdGeom.Camera(
            s.GetPrimAtPath("/World/Camera")
        ).CreateHorizontalApertureOffsetAttr(1),
    ),
    (
        "source_override",
        lambda s: (
            s.GetPrimAtPath("/_Library/One/PlateGeo/Mesh")
            .GetAttribute("orientation")
            .Set("leftHanded")
        ),
    ),
    (
        "clamped_point_light",
        lambda s: s.DefinePrim("/World/Lights/Point", "SphereLight"),
    ),
    (
        "tie_order",
        lambda s: (
            s.GetPrimAtPath("/World/Objects/n_Boom/n_Hero")
            .GetAttribute("kimo:drawOrder")
            .Set(0)
        ),
    ),
    ("rig", lambda s: s.DefinePrim("/World/Skeleton", "Skeleton")),
]:
    test = Usd.Stage.CreateInMemory()
    test.GetRootLayer().TransferContent(stage.GetRootLayer())
    edit(test)
    dest = path.parent / (name + ".usda")
    test.GetRootLayer().Export(str(dest))
    try:
        bridge.convert(dest, 0.025, "not-created.usda")
    except bridge.Unsupported:
        pass
    else:
        raise AssertionError("silent loss: " + name)
print(
    "OpenUSD applied geometry / parent placement / light / material edits; rejected 9 incompatible variants"
)

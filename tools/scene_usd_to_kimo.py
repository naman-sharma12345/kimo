#!/usr/bin/env python3
"""Return engine-native scene + stable-ID export arguments from a Kimo-dialect USDA.

Optional Pixar USD SDK; no Kimo runtime dependency. This is a strict interchange
profile, not a converter that drops arbitrary USD features. See docs/scene-usda.md.
"""

import argparse
import json
import math
import re
import struct
import sys
from pathlib import Path

from pxr import Gf, Sdf, Usd, UsdGeom, UsdLux, UsdRender, UsdShade


class Unsupported(ValueError):
    pass


def require(cond, why):
    if not cond:
        raise Unsupported(str(why))


def identifier(name):
    require(
        re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]{0,63}", name), f"invalid stable ID {name}"
    )
    return name


def xyz(v, s=1.0):
    return [s * v[0], -s * v[1], -s * v[2]]


def finite(v):
    return all(math.isfinite(x) for x in v)


def f32(x):
    # Round at the same boundary as Kimo's vertex stream; reject lost nonzero
    # coordinates rather than silently creating geometry on a different plane.
    y = struct.unpack(">f", struct.pack(">f", x))[0]
    require(
        math.isfinite(y) and (x == 0 or y != 0),
        "unrepresentable Kimo stream coordinate",
    )
    return y


def shape(p, typename, props=(), transforms=False, connections=()):
    require(
        p and p.GetTypeName() == typename and p.IsActive(),
        f"expected active {typename} at {p}",
    )
    for prop in p.GetAuthoredProperties():
        name = prop.GetName()
        require(
            name in props
            or (transforms and (name == "xformOpOrder" or name.startswith("xformOp:"))),
            f"unsupported property {prop.GetPath()}",
        )
        if isinstance(prop, Usd.Attribute):
            require(
                prop.GetNumTimeSamples() == 0,
                f"time samples unsupported: {prop.GetPath()}",
            )
            require(
                not prop.GetConnections() or name in connections,
                f"unsupported connection at {prop.GetPath()}",
            )
            require(
                not prop.HasAuthoredMetadata("colorSpace"),
                f"explicit per-attribute color conversion unsupported: {prop.GetPath()}",
            )
    if transforms:
        require(
            not UsdGeom.Xformable(p).GetResetXformStack(),
            f"reset transform stack unsupported at {p.GetPath()}",
        )
    return p


def children(p, expected):
    require(
        {x.GetName() for x in p.GetAllChildren()} == set(expected),
        f"unexpected children at {p.GetPath()}",
    )


# Convert Gf's row-vector USD transform to Kimo's column-vector affine.
def matrix(x, s):
    m = [[float(x[i][j]) for j in range(4)] for i in range(4)]
    require(
        all(finite(r) for r in m) and [r[3] for r in m] == [0, 0, 0, 1],
        "non-affine transform",
    )
    b = (1, -1, -1)
    rows = [
        [b[i] * b[j] * m[j][i] for j in range(3)] + [s * b[i] * m[3][i]]
        for i in range(3)
    ]
    require(
        all(finite(r) and max(map(abs, r)) <= 1e12 for r in rows),
        "unrepresentable Kimo world transform",
    )
    det = x.GetDeterminant3()
    cols = [Gf.Vec3d(*r[:3]) for r in m[:3]]
    vol = math.prod(v.GetLength() for v in cols)
    require(
        math.isfinite(det) and det != 0 and abs(det) >= 1e-6 * vol,
        "singular/ill-conditioned transform",
    )
    return rows + [[0, 0, 0, 1]]


def rigid(x):
    rows = [Gf.Vec3d(*r[:3]) for r in x[:3]]
    require(
        abs(Gf.Dot(rows[0], Gf.Cross(rows[1], rows[2])) - 1) < 1e-7
        and all(
            abs(Gf.Dot(a, b) - float(i == j)) < 1e-7
            for i, a in enumerate(rows)
            for j, b in enumerate(rows)
        ),
        "nonrigid camera/light pose unsupported",
    )


def mesh_stream(p, scale, remaining):
    shape(
        p,
        "Mesh",
        {
            "points",
            "normals",
            "extent",
            "orientation",
            "subdivisionScheme",
            "doubleSided",
            "faceVertexCounts",
            "faceVertexIndices",
            "primvars:st",
            "primvars:kimo:tangent",
        },
    )
    children(p, [])
    mesh = UsdGeom.Mesh(p)
    require(
        mesh.GetSubdivisionSchemeAttr().Get() == "none"
        and mesh.GetOrientationAttr().Get() == "rightHanded",
        "only right-handed polygonal meshes supported",
    )
    ns, pts = mesh.GetNormalsAttr().Get(), mesh.GetPointsAttr().Get()
    counts, indices = (
        mesh.GetFaceVertexCountsAttr().Get(),
        mesh.GetFaceVertexIndicesAttr().Get(),
    )
    require(
        pts is not None
        and counts is not None
        and indices is not None
        and ns is not None,
        "mesh points, normals and topology required",
    )
    n, nt = len(pts), len(counts)
    require(
        0 < n <= remaining[0] and 0 < nt <= remaining[1],
        "return-path mesh budget exceeded",
    )
    remaining[0] -= n
    remaining[1] -= nt
    require(
        all(c == 3 for c in counts)
        and len(indices) == 3 * nt
        and len(ns) == n
        and mesh.GetNormalsInterpolation() == "vertex",
        "expected indexed triangles + vertex normals",
    )
    pv = UsdGeom.PrimvarsAPI(p)
    uv = pv.GetPrimvar("st")
    tg = pv.GetPrimvar("kimo:tangent")
    for channel, ty in [
        (uv, Sdf.ValueTypeNames.TexCoord2fArray),
        (tg, Sdf.ValueTypeNames.Float4Array),
    ]:
        require(
            channel
            and channel.GetTypeName() == ty
            and channel.GetInterpolation() == "vertex"
            and not channel.IsIndexed(),
            "expected unindexed vertex st/tangent data",
        )
    uv, tg = uv.Get(), tg.Get()
    require(
        uv is not None and tg is not None and len(uv) == len(tg) == n,
        "UV/tangent cardinality",
    )
    vs = []
    for point, normal, st, t in zip(pts, ns, uv, tg):
        pos = [f32(x) for x in xyz(point, scale)]
        normal, tangent = xyz(normal), xyz(t)
        require(
            max(map(abs, pos)) <= 1e9
            and finite(normal + tangent + list(st))
            and abs(t[3]) == 1
            and abs(math.fsum(v * v for v in normal) - 1) <= 1e-4
            and abs(math.fsum(v * v for v in tangent) - 1) <= 1e-4
            and abs(math.fsum(x * y for x, y in zip(normal, tangent))) <= 1e-4,
            "invalid vertex attributes",
        )
        vs.append(
            {
                "position": pos,
                "normal": normal,
                "tangent": tangent + [float(t[3])],
                "uv": list(st),
            }
        )
    tris = []
    for i in range(0, len(indices), 3):
        tri = [int(x) for x in indices[i : i + 3]]
        require(all(0 <= k < n for k in tri), "vertex index out of range")
        a, b, c = [Gf.Vec3d(*vs[k]["position"]) for k in tri]
        require(
            Gf.Cross(b - a, c - a).GetLength() > 0, "degenerate triangles unsupported"
        )
        tris.append(tri)
    return {"kind": "stream", "stream": {"vertices": vs, "indices": tris}}


def lens_data(camera, cache, w, h, mpu, kscale):
    shape(
        camera.GetPrim(),
        "Camera",
        {
            "projection",
            "verticalAperture",
            "horizontalAperture",
            "focalLength",
            "clippingRange",
            "horizontalApertureOffset",
            "verticalApertureOffset",
        },
        transforms=True,
    )
    children(camera.GetPrim(), [])
    lens = camera.GetCamera()
    require(
        lens.projection == Gf.Camera.Perspective
        and lens.horizontalApertureOffset == 0
        and lens.verticalApertureOffset == 0,
        "only centered perspective camera supported",
    )
    x = matrix(cache.GetLocalToWorldTransform(camera.GetPrim()), kscale)
    rigid(x)
    near, far = lens.clippingRange.min * kscale, lens.clippingRange.max * kscale
    values = [
        lens.horizontalAperture,
        lens.verticalAperture,
        lens.focalLength,
        near,
        far,
    ]
    require(
        finite(values)
        and min(values) > 0
        and far > near
        and math.isclose(
            lens.horizontalAperture / lens.verticalAperture, w / h, rel_tol=3e-7
        ),
        "invalid camera clipping/lens/raster agreement",
    )
    # Solve Ry(pan)*Rx(tilt)*Rz(roll). At the pole only the combined roll/pan
    # is observable: pick roll=0 without changing the actual orientation.
    ct = math.hypot(x[1][0], x[1][1])
    tilt = math.atan2(-x[1][2], ct)
    if ct < 1e-12:
        roll, pan = 0, math.atan2(-x[2][0], x[0][0])
    else:
        roll, pan = math.atan2(x[1][0], x[1][1]), math.atan2(x[0][2], x[2][2])
    return {
        "eye": [x[i][3] for i in range(3)],
        "pan": math.degrees(pan),
        "tilt": math.degrees(tilt),
        "roll": math.degrees(roll),
        "sensor_height": lens.verticalAperture * mpu * 100,
        "focal_length": lens.focalLength * mpu * 100,
        "near": near,
    }, far


def convert(src, meters, target):
    path = Path(src)
    require(
        path.suffix.lower() == ".usda"
        and path.is_file()
        and path.stat().st_size <= 32 * (1 << 20),
        "return path accepts one local USDA <=32 MiB (not USDC/USDZ)",
    )
    require(
        math.isfinite(meters) and meters > 0, "positive meters-per-scene-unit required"
    )
    # Inspect the single Sdf layer before composition. Do not load arbitrary
    # external assets or sublayers to discover that they aren't in our profile.
    layer = Sdf.Layer.FindOrOpen(str(path.resolve()))
    require(
        layer and not layer.subLayerPaths and not any(layer.GetExternalReferences()),
        "external layers/references unsupported",
    )
    stage = Usd.Stage.Open(layer, load=Usd.Stage.LoadNone)
    require(stage and not stage.GetCompositionErrors(), "unable to compose scene")
    root = stage.GetDefaultPrim()
    require(
        root
        and root.GetPath().pathString == "/World"
        and UsdGeom.StageHasAuthoredMetersPerUnit(stage)
        and stage.HasAuthoredMetadata("upAxis")
        and UsdGeom.GetStageUpAxis(stage) == "Y",
        "expected /World, explicit metersPerUnit and Y-up stage",
    )
    mpu = UsdGeom.GetStageMetersPerUnit(stage)
    ks = mpu / meters
    require(finite([mpu, ks]) and min(mpu, ks) > 0, "invalid stage scale")
    # Only the exported hierarchy/profile is understood. Don't silently flatten
    # unrecognized lights, authored visibility, animation, subsets, variants or FX.
    for i, p in enumerate(stage.TraverseAll()):
        require(
            i < 2500
            and p.IsActive()
            and not p.HasAuthoredPayloads()
            and not p.HasVariantSets()
            and not p.HasAuthoredInherits()
            and not p.HasAuthoredSpecializes(),
            f"unsupported composition at {p.GetPath()}",
        )
        require(
            not p.HasAuthoredMetadata("clips")
            and not p.HasAuthoredMetadata("clipSets"),
            "time clips unsupported",
        )
        require(
            all(
                reln in ["MaterialBindingAPI"]
                for reln in p.GetAppliedSchemas()
                if not reln
                in (
                    "NodeDefAPI",
                    "LightAPI",
                    "LightListAPI",
                    "CollectionAPI:lightLink",
                    "CollectionAPI:shadowLink",
                )
            ),
            f"unsupported applied schema at {p.GetPath()}",
        )
    require(
        set(layer.pseudoRoot.ListInfoKeys())
        <= {
            "defaultPrim",
            "upAxis",
            "metersPerUnit",
            "renderSettingsPrimPath",
            "documentation",
            "comment",
            "timeCodesPerSecond",
            "framesPerSecond",
        },
        "unsupported stage metadata or time samples",
    )
    children(stage.GetPseudoRoot(), ["_Library", "World"])
    children(root, ["Objects", "Looks", "Lights", "Camera", "Render"])
    shape(root, "Xform", transforms=True)
    get = stage.GetPrimAtPath
    lib = get("/_Library")
    children(lib, ["One", "Two", "Meshes"])
    shape(lib, "")
    mats, objs, lights = (
        get("/World/Looks"),
        get("/World/Objects"),
        get("/World/Lights"),
    )
    shape(mats, "Scope")
    shape(objs, "Xform", transforms=True)
    shape(lights, "Scope")
    render = shape(get("/World/Render"), "Scope")
    children(render, ["Settings"])
    cfg = UsdRender.Settings(
        shape(
            get("/World/Render/Settings"),
            "RenderSettings",
            ["resolution", "pixelAspectRatio", "camera"],
        )
    )
    children(cfg.GetPrim(), [])
    require(
        cfg.GetCameraRel().GetTargets() == [Sdf.Path("/World/Camera")]
        and cfg.GetPixelAspectRatioAttr().Get() == 1
        and stage.GetMetadata("renderSettingsPrimPath") == "/World/Render/Settings",
        "unexpected render camera or pixel aspect",
    )
    w, h = cfg.GetResolutionAttr().Get()
    require(0 < w <= 2**31 - 1 and 0 < h <= 2**31 - 1, "bad raster")
    cache = UsdGeom.XformCache()
    camera, far = lens_data(UsdGeom.Camera(get("/World/Camera")), cache, w, h, mpu, ks)
    ids = {"sources": [], "nodes": [], "materials": [], "lights": [], "parents": {}}
    scene = {
        "sources": [],
        "nodes": [],
        "materials": [],
        "lights": [],
        "camera": camera,
    }
    # By design, the importer returns editable raw indexed meshes, not a claim
    # that procedural parameters can be inferred from tessellated geometry.
    meshlib = shape(get("/_Library/Meshes"), "Scope")
    for side in ("One", "Two"):
        template = shape(get("/_Library/" + side), "Scope")
        children(template, [p.GetName() for p in meshlib.GetAllChildren()])
    remaining = [100000, 150000]
    for p in meshlib.GetAllChildren():
        require(len(ids["sources"]) < 64, "too many mesh sources")
        name = identifier(p.GetName())
        ids["sources"].append(name)
        scene["sources"].append(mesh_stream(p, ks, remaining))
        for alias, side in [("One", False), ("Two", True)]:
            xf = shape(get(f"/_Library/{alias}/{name}"), "Xform")
            children(xf, ["Mesh"])
            proxy = get(f"/_Library/{alias}/{name}/Mesh")
            # Direct template overrides may only switch sides. A shape delta at
            # this location is not a shared editable source; reject rather than lose it.
            specs = proxy.GetPrimStack()
            require(
                len(specs) == 2
                and specs[-1].path == p.GetPath()
                and set(specs[0].properties.keys()) == {"doubleSided"}
                and UsdGeom.Mesh(proxy).GetDoubleSidedAttr().Get() == side,
                f"unsupported per-prototype mesh edits: {proxy.GetPath()}",
            )
            children(proxy, [])
    for p in mats.GetAllChildren():
        name = identifier(p.GetName())
        require(len(ids["materials"]) < 64, "too many materials")
        shape(
            p,
            "Material",
            [
                "outputs:surface",
                "kimo:doubleSided",
                "kimo:aoStrength",
                "kimo:normalScale",
            ],
            connections=["outputs:surface"],
        )
        children(p, ["Surface"])
        shader = UsdShade.Shader(
            shape(
                p.GetChild("Surface"),
                "Shader",
                [
                    "info:id",
                    "inputs:diffuseColor",
                    "inputs:roughness",
                    "inputs:metallic",
                    "outputs:surface",
                ],
            )
        )
        children(shader.GetPrim(), [])
        require(
            shader.GetIdAttr().Get() == "UsdPreviewSurface"
            and p.GetAttribute("outputs:surface").GetConnections()
            == [shader.GetOutput("surface").GetAttr().GetPath()],
            "only directly connected UsdPreviewSurface is supported",
        )
        color = list(shader.GetInput("diffuseColor").Get())
        r = shader.GetInput("roughness").Get()
        m = shader.GetInput("metallic").Get()
        require(
            all(math.isfinite(x) and 0 <= x <= 1 for x in color + [r, m]),
            "invalid scalar material",
        )

        def custom(k, fallback, prim=p):
            attr = prim.GetAttribute("kimo:" + k)
            return attr.Get() if attr else fallback

        side = custom("doubleSided", False)
        require(type(side) is bool, "invalid doubleSided material metadata")
        ao, normal = custom("aoStrength", 1.0), custom("normalScale", 1.0)
        require(
            finite([ao, normal]) and 0 <= ao <= 1 and abs(normal) <= 100,
            "invalid scalar material metadata",
        )
        ids["materials"].append(name)
        scene["materials"].append(
            {
                "albedo": color,
                "roughness": r,
                "metallic": m,
                "ao_strength": ao,
                "normal_scale": normal,
                "double_sided": side,
            }
        )
    sides = {}
    draw_order = []

    def visit(p, parent, depth):
        require(depth <= 32 and len(ids["nodes"]) < 256, "node/depth limit")
        shape(p, "Xform", ["kimo:nodeId", "kimo:drawOrder"], transforms=True)
        order = p.GetAttribute("kimo:drawOrder")
        require(
            order and type(order.Get()) is int,
            "missing Kimo draw order: exact-depth ties require explicit order",
        )
        draw_order.append(order.Get())
        name = identifier(p.GetAttribute("kimo:nodeId").Get())
        require(
            p.GetName() == "n_" + name and name not in ids["nodes"],
            "missing/divergent/duplicate node ID",
        )
        a = shape(p.GetChild("Asset"), "Xform", ["material:binding"])
        require(
            a.IsInstance()
            and len(a.GetPrototype().GetAllChildren()) == 1
            and a.GetChild("Mesh").IsInstanceProxy(),
            "expected single native mesh instance",
        )
        mesh = a.GetChild("Mesh")
        specs = mesh.GetPrimStack()
        source = specs[-1].path
        require(
            source.GetParentPath() == meshlib.GetPath(),
            "unrecognized instance mesh source",
        )
        name_src = source.name
        require(name_src in ids["sources"], "missing source")
        proto = specs[0].path
        require(
            len(specs) == 2
            and str(proto)
            in [f"/_Library/One/{name_src}/Mesh", f"/_Library/Two/{name_src}/Mesh"],
            "unrecognized instance assembly",
        )
        targets = a.GetRelationship("material:binding").GetTargets()
        require(
            len(targets) == 1
            and targets[0].GetParentPath() == mats.GetPath()
            and targets[0].name in ids["materials"],
            "invalid material target",
        )
        mi = ids["materials"].index(targets[0].name)
        require(
            UsdShade.MaterialBindingAPI(mesh).ComputeBoundMaterial()[0].GetPath()
            == targets[0],
            "conflicting material binding",
        )
        two = UsdGeom.Mesh(mesh).GetDoubleSidedAttr().Get()
        require(
            sides.setdefault(mi, two) == two,
            "one material used with conflicting sidedness",
        )
        scene["materials"][mi]["double_sided"] = two
        ids["nodes"].append(name)
        if parent is not None:
            ids["parents"][name] = parent
        scene["nodes"].append(
            {
                "source": ids["sources"].index(name_src),
                "world": matrix(cache.GetLocalToWorldTransform(p), ks),
                "material": mi,
            }
        )
        for child in p.GetAllChildren():
            if child != a:
                visit(child, name, depth + 1)

    for p in objs.GetAllChildren():
        visit(p, None, 1)
    require(
        sorted(draw_order) == list(range(len(draw_order))),
        "draw order must be a permutation of node indices",
    )
    by_draw = sorted(zip(draw_order, ids["nodes"], scene["nodes"]), key=lambda t: t[0])
    ids["nodes"] = [item[1] for item in by_draw]
    scene["nodes"] = [item[2] for item in by_draw]
    for p in lights.GetAllChildren():
        require(len(ids["lights"]) < 64, "too many lights")
        name = identifier(p.GetName())
        shape(
            p,
            "DistantLight",
            ["inputs:angle", "inputs:normalize", "inputs:intensity", "inputs:color"],
            transforms=True,
        )
        children(p, [])
        l = UsdLux.DistantLight(p)
        require(
            l.GetNormalizeAttr().Get() and l.GetAngleAttr().Get() == 0,
            "unsupported light normalization/angular size",
        )
        xfm = cache.GetLocalToWorldTransform(p)
        rigid(matrix(xfm, ks))
        direction = xyz(xfm.TransformDir(Gf.Vec3d(0, 0, -1)).GetNormalized())
        rgb = [v * l.GetIntensityAttr().Get() for v in l.GetColorAttr().Get()]
        require(
            all(math.isfinite(v) and 0 <= v <= 1e9 for v in rgb),
            "invalid light color/intensity",
        )
        ids["lights"].append(name)
        scene["lights"].append(
            {"kind": "directional", "radiance": rgb, "travel_direction": direction}
        )
    return {
        "path": str(target),
        "scene": scene,
        "ids": ids,
        "meters_per_scene_unit": meters,
        "meters_per_unit": mpu,
        "width": w,
        "height": h,
        "far": far,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage")
    parser.add_argument("--meters-per-scene-unit", type=float, required=True)
    parser.add_argument(
        "--target-path",
        required=True,
        help="New path for re-export; this converter itself writes only JSON to stdout.",
    )
    a = parser.parse_args()
    try:
        data = convert(a.stage, a.meters_per_scene_unit, a.target_path)
        print(json.dumps(data, allow_nan=False, separators=(",", ":")))
    except (
        AttributeError,
        IndexError,
        KeyError,
        OSError,
        OverflowError,
        RuntimeError,
        TypeError,
        ValueError,
    ) as exc:
        print(f"scene conversion refused: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

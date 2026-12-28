#!/usr/bin/env python3
"""Import a reviewed *foreign* single-layer static OpenUSD scene into Kimo JSON.

Optional official Pixar USD SDK. No DCC-specific/private Kimo tags, no asset
resolver calls for a foreign scene, no native renderer dependency here. The
result is an ordinary editable native Scene, usable by native beauty and the
registered composite engine. See docs/foreign-scene-usd.md for the strict scope.
"""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import struct
import sys

from pxr import Gf, Sdf, Tf, Usd, UsdGeom, UsdLux, UsdRender, UsdShade

# Share the established coordinate/camera conversion, not the old private
# Kimo-dialect stage admission policy.
from scene_usd_to_kimo import (
    Unsupported, children, finite, f32, lens_data, matrix, require, rigid, shape, xyz,
)

MAX_BYTES = 32 * 1024 * 1024
MAX_PRIMS = 1024
MAX_SPECS = 32_768
MAX_CORNERS = 100_000
MAX_TRIANGLES = 150_000
MAX_POINTS = 100_000
MAX_VALUES = 300_000
ALLOWED_PRIM_TYPES = {"", "Xform", "Scope", "Mesh", "Material", "Shader",
                      "DistantLight", "Camera", "RenderSettings"}
MAX_ENTITIES = 64
REPARSE = 0x400
SCHEMA = "kimo.foreign-usd-lookdev.1"


def regular_identity(st):
    require(stat.S_ISREG(st.st_mode) and not getattr(st, "st_file_attributes", 0) & REPARSE,
            "reviewed source must be a regular non-reparse file")
    return st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns


def nofollow_fd(path):
    if sys.platform != "win32":
        return os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    # Open the final component itself, not a reparse target. os.open alone does
    # not expose OPEN_REPARSE_POINT on Windows. The returned CRT fd owns the handle.
    import ctypes
    from ctypes import wintypes
    import msvcrt
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    create = k.CreateFileW
    create.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
                       wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE)
    create.restype = wintypes.HANDLE
    close = k.CloseHandle
    close.argtypes = (wintypes.HANDLE,)
    close.restype = wintypes.BOOL

    class Info(ctypes.Structure):
        _fields_ = [("attrs", wintypes.DWORD), ("created", wintypes.FILETIME),
                    ("accessed", wintypes.FILETIME), ("written", wintypes.FILETIME),
                    ("volume", wintypes.DWORD), ("size_high", wintypes.DWORD),
                    ("size_low", wintypes.DWORD), ("links", wintypes.DWORD),
                    ("index_high", wintypes.DWORD), ("index_low", wintypes.DWORD)]

    info_fn = k.GetFileInformationByHandle
    info_fn.argtypes = (wintypes.HANDLE, ctypes.POINTER(Info))
    info_fn.restype = wintypes.BOOL
    handle = create(str(path), 0x80000000, 7, None, 3, 0x00200000 | 0x08000000, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        info = Info()
        if not info_fn(handle, ctypes.byref(info)):
            raise ctypes.WinError(ctypes.get_last_error())
        require(not info.attrs & (REPARSE | 0x10), "source reparse point/directory unsupported")
        fd = msvcrt.open_osfhandle(handle, os.O_RDONLY | os.O_BINARY | os.O_NOINHERIT)
    except BaseException:
        close(handle)
        raise
    return fd


def local_absolute_usda(path):
    return (path.is_absolute() and path.suffix.lower() == ".usda"
            and (sys.platform != "win32" or re.fullmatch(r"[A-Za-z]:", path.drive)))


def reviewed_snapshot(path, digest):
    require(local_absolute_usda(path), "reviewed source must be an absolute local .usda path")
    require(re.fullmatch(r"[0-9a-f]{64}", digest), "reviewed lowercase SHA256 required")
    # Reject symlink/reparse final components even before opening them. The
    # regular-handle read remains independently bounded against source races.
    before = regular_identity(path.lstat())
    require(0 < before[2] <= MAX_BYTES, "reviewed USDA byte budget 1..32 MiB")
    with os.fdopen(nofollow_fd(path), "rb") as file:
        require(regular_identity(os.fstat(file.fileno())) == before,
                "source changed while opening")
        data = file.read(before[2] + 1)
        require(len(data) == before[2] and regular_identity(os.fstat(file.fileno())) == before,
                "source changed while reading")
    require(regular_identity(path.lstat()) == before, "source identity changed while reading")
    require(hashlib.sha256(data).hexdigest() == digest, "reviewed USDA SHA256 mismatch")
    require(data.startswith(b"#usda 1.0") and b"\x00" not in data, "expected USDA text")
    return data, before


def admitted_layer(data):
    """Inspect the uncomposed anonymous Sdf layer *before* opening Usd.Stage."""
    layer = Sdf.Layer.CreateAnonymous("reviewed-foreign.usda")
    require(layer.ImportFromString(data.decode("utf-8", errors="strict")), "malformed USDA")
    require(not layer.subLayerPaths, "external sublayers unsupported")
    count = 0
    prims = 0

    def inspect(path):
        nonlocal count, prims
        count += 1
        require(count <= MAX_SPECS and path.pathElementCount <= 34 and len(str(path)) <= 4096,
                "foreign scene spec/depth/path budget")
        obj = layer.GetObjectAtPath(path)
        if obj is None:
            # Normal list-op target/connection entries are not standalone specs.
            require(path.IsTargetPath(), "unrecognized uncomposed scene spec")
            return
        fields = set(obj.ListInfoKeys())
        if isinstance(obj, Sdf.PseudoRootSpec):
            allowed = {"defaultPrim", "upAxis", "metersPerUnit", "renderSettingsPrimPath",
                       "comment", "documentation", "framesPerSecond", "timeCodesPerSecond"}
        elif isinstance(obj, Sdf.PrimSpec):
            prims += 1
            require(prims <= MAX_PRIMS and path.pathElementCount <= 32
                    and obj.specifier == Sdf.SpecifierDef,
                    "foreign scene needs bounded concrete def prims/depth")
            require(obj.typeName in ALLOWED_PRIM_TYPES,
                    f"unsupported uncomposed prim type {obj.typeName!r} at {path}")
            allowed = {"specifier", "typeName", "apiSchemas", "kind", "documentation", "comment"}
            if "apiSchemas" in fields:
                schemas = obj.GetInfo("apiSchemas")
                require(not schemas.deletedItems and not schemas.orderedItems
                        and set(schemas.GetAddedOrExplicitItems()) <=
                        ({"MaterialBindingAPI"} if obj.typeName == "Mesh" else set()),
                        f"unsupported uncomposed applied schemas at {path}")
            # No authored reference/payload/variant/inherit/clip/active/instance
            # arcs are admitted, including internal arcs. Do not compose first.
        elif isinstance(obj, Sdf.AttributeSpec):
            allowed = {"custom", "typeName", "variability", "default", "connectionPaths",
                       "interpolation", "elementSize", "documentation"}
            require(str(obj.typeName) not in ("asset", "asset[]"), "asset-valued inputs unsupported")
            require(not obj.custom, "custom attributes unsupported")
            if "interpolation" in fields or "elementSize" in fields:
                require(obj.name in ("normals", "primvars:st"), "unsupported interpolation metadata")
            if "elementSize" in fields:
                require(obj.GetInfo("elementSize") == 1, "unsupported primvar element size")
        elif isinstance(obj, Sdf.RelationshipSpec):
            allowed = {"custom", "variability", "targetPaths", "documentation"}
        else:
            raise Unsupported(f"unsupported uncomposed spec at {path}")
        require(fields <= allowed, f"unsupported uncomposed field(s) {sorted(fields-allowed)} at {path}")
        for field in ("connectionPaths", "targetPaths"):
            if field in fields:
                paths = obj.GetInfo(field)
                require(not paths.deletedItems and not paths.orderedItems and
                        all(t.IsAbsolutePath() and (t.IsPropertyPath() if field == "connectionPaths"
                            else t.IsPrimPath()) for t in paths.GetAddedOrExplicitItems()),
                        f"unsupported uncomposed target/connection list at {path}")

    layer.Traverse(Sdf.Path.absoluteRootPath, inspect)
    require(not layer.GetExternalReferences(), "external references unsupported")
    return layer


def check_prim(p, typename, props=(), transforms=False, connections=()):
    shape(p, typename, props, transforms=transforms, connections=connections)
    require(not p.IsInstance() and not p.IsInstanceProxy(), "native USD instances unsupported")
    permitted = ["MaterialBindingAPI"] if typename == "Mesh" else []
    # DistantLight has built-in LightAPI/collections; applied schema list from
    # composed prim contains built-ins, unlike the uncomposed metadata.
    spec = p.GetPrimStack()[0]
    if spec.HasInfo("apiSchemas"):
        authored = spec.GetInfo("apiSchemas")
        require(not authored.deletedItems and not authored.orderedItems
                and set(authored.GetAddedOrExplicitItems()) <= set(permitted),
                f"unsupported applied API schemas at {p.GetPath()}")
    if transforms:
        xf = UsdGeom.Xformable(p)
        ops = xf.GetOrderedXformOps()
        authored_order = list(xf.GetXformOpOrderAttr().Get() or [])
        require([op.GetOpName() for op in ops] == authored_order,
                f"malformed/ignored transform op order at {p.GetPath()}")
        require(all(op.GetAttr().Get() is not None for op in ops),
                f"missing transform op value at {p.GetPath()}")
        used = {op.GetOpName().removeprefix("!invert!") for op in ops}
        unused = [a.GetName() for a in p.GetAuthoredAttributes()
                  if a.GetName().startswith("xformOp:") and a.GetName() not in used]
        require(not unused, f"unused authored transform ops at {p.GetPath()}")
    return p


def scalar_surface(p):
    check_prim(p, "Material", ["outputs:surface"], connections=["outputs:surface"])
    material = UsdShade.Material(p)
    children_names = list(p.GetAllChildren())
    require(len(children_names) == 1, "direct single PreviewSurface shader required")
    sh = children_names[0]
    props = {"info:id", "outputs:surface", "inputs:diffuseColor", "inputs:metallic",
             "inputs:roughness", "inputs:useSpecularWorkflow", "inputs:opacity",
             "inputs:opacityThreshold", "inputs:emissiveColor", "inputs:ior",
             "inputs:occlusion", "inputs:clearcoat", "inputs:displacement"}
    check_prim(sh, "Shader", props)
    children(sh, [])
    shader = UsdShade.Shader(sh)
    require(shader.GetIdAttr().Get() == "UsdPreviewSurface"
            and material.GetSurfaceOutput().GetAttr().GetConnections()
            == [shader.GetOutput("surface").GetAttr().GetPath()],
            "direct universal UsdPreviewSurface connection required")

    def get(name, ty, mandatory=False, neutral=None):
        i = shader.GetInput(name)
        if not i:
            require(not mandatory, f"explicit PreviewSurface {name} required")
            return neutral
        require(i.GetTypeName() == ty and i.Get() is not None,
                f"invalid scalar PreviewSurface {name}")
        return i.Get()

    types = Sdf.ValueTypeNames
    color = list(get("diffuseColor", types.Color3f, True))
    metallic = get("metallic", types.Float, True)
    roughness = get("roughness", types.Float, True)
    for name, ty, neutral in [
        ("useSpecularWorkflow", types.Int, 0), ("opacity", types.Float, 1.),
        ("opacityThreshold", types.Float, 0.), ("emissiveColor", types.Color3f, Gf.Vec3f(0.)),
        ("ior", types.Float, 1.5), ("occlusion", types.Float, 1.),
        ("clearcoat", types.Float, 0.), ("displacement", types.Float, 0.),
    ]:
        require(get(name, ty, neutral=neutral) == neutral,
                f"unsupported non-neutral PreviewSurface {name}")
    require(finite(color + [metallic, roughness])
            and all(0. <= c <= 1. for c in color + [metallic]) and .001 <= roughness <= 1.,
            "bounded scalar PreviewSurface diffuse/metallic/roughness required")
    return dict(albedo=color, metallic=metallic, roughness=roughness,
                base=None, metal_rough=None, occlusion=None, normal=None,
                ao_strength=1., normal_scale=1., double_sided=False)


def unit_placeholder_tangent(normal):
    # Scalar-only profile: explicitly not an imported or MikkTSpace tangent
    # basis. Use the same geometric choice as the existing native helper.
    n = Gf.Vec3d(*normal)
    a = Gf.Vec3d(1., 0., 0.) if abs(n[0]) < .8 else Gf.Vec3d(0., 1., 0.)
    return [f32(x) for x in Gf.Cross(n, a).GetNormalized()] + [1.]


def nondegenerate(points):
    a, b, c = (Gf.Vec3d(*p) for p in points)
    return Gf.Cross(b - a, c - a).GetLength() > 0.


def mesh_stream(p, scale, world, world_gf, camera_inverse, far_stage, remaining):
    check_prim(p, "Mesh", ["points", "normals", "extent", "orientation", "subdivisionScheme",
                           "doubleSided", "faceVertexCounts", "faceVertexIndices",
                           "primvars:st", "primvars:st:indices", "material:binding"], transforms=True)
    children(p, [])
    mesh = UsdGeom.Mesh(p)
    require(mesh.GetDoubleSidedAttr().GetTypeName() == Sdf.ValueTypeNames.Bool
            and mesh.GetOrientationAttr().GetTypeName() == Sdf.ValueTypeNames.Token
            and mesh.GetSubdivisionSchemeAttr().GetTypeName() == Sdf.ValueTypeNames.Token
            and mesh.GetExtentAttr().GetTypeName() == Sdf.ValueTypeNames.Float3Array,
            "standard mesh style attribute types required")
    require(mesh.GetSubdivisionSchemeAttr().Get() == "none"
            and mesh.GetOrientationAttr().Get() == "rightHanded",
            "explicit right-handed polygonal triangles (subdivisionScheme=none) required")
    attrs = (mesh.GetPointsAttr(), mesh.GetFaceVertexCountsAttr(),
             mesh.GetFaceVertexIndicesAttr(), mesh.GetNormalsAttr())
    require([a.GetTypeName() for a in attrs] == [Sdf.ValueTypeNames.Point3fArray,
            Sdf.ValueTypeNames.IntArray, Sdf.ValueTypeNames.IntArray, Sdf.ValueTypeNames.Normal3fArray],
            "standard typed geometry attributes required")
    pts, counts, indices, normals = (a.Get() for a in attrs)
    require(pts is not None and counts is not None and indices is not None and normals is not None,
            "explicit mesh topology, points and normals required")
    n, f = len(pts), len(counts)
    corners = 3 * f
    require(0 < n <= remaining[0] and 0 < f <= remaining[1] and corners <= remaining[2],
            "foreign mesh/corner budget exceeded")
    remaining[0] -= n
    remaining[1] -= f
    remaining[2] -= corners
    require(len(indices) == corners and all(k == 3 for k in counts)
            and all(0 <= i < n for i in indices) and len(set(indices)) == n,
            "indexed triangle topology (all points used) required")
    normalized = mesh.GetNormalsInterpolation()
    normal_count = n if normalized == "vertex" else corners
    require(normalized in ("vertex", "faceVarying") and len(normals) == normal_count
            and all(finite(v) and abs(math.fsum(float(q)**2 for q in v) - 1.) <= 1e-4 for v in normals),
            "explicit unit vertex or faceVarying normal data required")

    local = [[f32(x) for x in xyz(v, scale)] for v in pts]
    require(all(max(map(abs, v)) <= 1e9 for v in local), "native local position bound")
    # USD camera far plane has no native equivalent: refuse any geometry that
    # could cross it, including offscreen geometry. Test both SDK exact source
    # and actual native float32 transformed geometry.
    world32 = [[f32(world[i][0]*v[0] + world[i][1]*v[1] + world[i][2]*v[2] + world[i][3])
                for i in range(3)] for v in local]
    require(all(max(map(abs, v)) <= 1e9 for v in world32), "native world position bound")
    for pt in pts:
        depth = -camera_inverse.Transform(world_gf.Transform(Gf.Vec3d(*pt)))[2]
        require(math.isfinite(depth) and depth <= far_stage, "USD geometry exceeds authored far clip")
    # world32 gives source-world after native placement quantization. Convert
    # back to stage coordinates and test the finite source camera volume.
    for pos in world32:
        depth = -camera_inverse.Transform(Gf.Vec3d(*xyz(pos, 1./scale)))[2]
        require(math.isfinite(depth) and depth <= far_stage, "native geometry exceeds USD far clip")
    ext = mesh.GetExtentAttr().Get()
    if ext is not None:
        require(len(ext) == 2 and all(finite(v) for v in ext)
                and all(ext[0][i] <= v[i] <= ext[1][i] for v in pts for i in range(3)),
                "invalid authored mesh extent")

    pv = UsdGeom.PrimvarsAPI(p).GetPrimvar("st")
    uv_mode = "placeholder_zero"
    st_values = None
    if pv:
        interp = pv.GetInterpolation()
        require(pv.GetTypeName() == Sdf.ValueTypeNames.TexCoord2fArray
                and interp in ("vertex", "faceVarying") and pv.GetElementSize() == 1,
                "standard vertex/faceVarying texCoord2f st required")
        st_values = pv.Get()
        wanted = n if interp == "vertex" else corners
        require(st_values is not None and 0 < len(st_values) <= remaining[3]
                and all(finite(v) for v in st_values), "invalid st value cardinality/budget")
        remaining[3] -= len(st_values)
        sti = pv.GetIndices() if pv.IsIndexed() else None
        require((sti is None and len(st_values) == wanted) or
                (sti is not None and len(sti) == wanted and all(0 <= k < len(st_values) for k in sti)),
                "invalid indexed st cardinality/range")
        uv_mode = interp + ("_indexed" if sti is not None else "")
    else:
        require(not p.HasAuthoredProperty("primvars:st:indices"), "orphan st index array")

    out = []
    tris = []
    unique = {}
    for k in range(0, corners, 3):
        pi = [int(indices[k + i]) for i in range(3)]
        require(nondegenerate([local[i] for i in pi]) and nondegenerate([world32[i] for i in pi]),
                "degenerate local/world float32 triangle")
        tri = []
        for i, point in enumerate(pi):
            ci = k + i
            normal = [f32(q) for q in xyz(normals[point if normalized == "vertex" else ci])]
            uv = [0., 0.]
            if st_values is not None:
                ui = point if interp == "vertex" else ci
                uv = [f32(q) for q in st_values[sti[ui] if sti is not None else ui]]
            key = (point, struct.pack("<5f", *normal, *uv))
            if key not in unique:
                unique[key] = len(out)
                out.append(dict(position=local[point], normal=normal, uv=uv,
                                tangent=unit_placeholder_tangent(normal)))
            tri.append(unique[key])
        tris.append(tri)
    return dict(kind="stream", stream=dict(vertices=out, indices=tris)), dict(
        source_path=str(p.GetPath()), source_points=n, triangles=f,
        split_vertices=len(out), normal_interpolation=normalized, st=uv_mode,
        tangent="deterministic_orthonormal_placeholder_scalar_only")


def identifier_for(prefix, path):
    return prefix + "_" + hashlib.sha256(path.encode("utf-8")).hexdigest()[:40]


def convert_stage(layer, meters, target, gamut, white):
    # All external arcs/assets are already excluded in uncomposed layer.
    stage = Usd.Stage.Open(layer, load=Usd.Stage.LoadNone)
    require(stage and not stage.GetCompositionErrors()
            and UsdGeom.StageHasAuthoredMetersPerUnit(stage)
            and stage.HasAuthoredMetadata("upAxis")
            and UsdGeom.GetStageUpAxis(stage) == "Y", "require explicit Y-up metric stage")
    mpu = UsdGeom.GetStageMetersPerUnit(stage)
    scale = mpu / meters
    require(finite([mpu, scale]) and 1e-9 <= mpu <= 1e6 and 1e-9 <= scale <= 1e9,
            "bounded physical unit conversion")
    buckets = {t: [] for t in ("Mesh", "Material", "DistantLight", "Camera", "RenderSettings")}
    group_paths = []
    for p in stage.TraverseAll():
        t = p.GetTypeName()
        if t in ("Xform", "Scope", ""):
            check_prim(p, t, transforms=t == "Xform")
            group_paths.append(str(p.GetPath()))
        elif t in buckets:
            buckets[t].append(p)
        elif t != "Shader" or p.GetParent().GetTypeName() != "Material":
            raise Unsupported(f"unsupported stage prim type {t!r} at {p.GetPath()}")
        # Other scopes cannot be parents of geometry/cameras/etc.
        require(p.GetParent().IsPseudoRoot()
                or p.GetParent().GetTypeName() in ("Xform", "Scope", "")
                or (t == "Shader" and p.GetParent().GetTypeName() == "Material"),
                f"unsupported scene parent at {p.GetPath()}")
    for v in buckets.values():
        v.sort(key=lambda p: str(p.GetPath()))
    require(1 <= len(buckets["Mesh"]) <= MAX_ENTITIES
            and 1 <= len(buckets["Material"]) <= MAX_ENTITIES
            and 1 <= len(buckets["DistantLight"]) <= MAX_ENTITIES
            and len(buckets["Camera"]) == len(buckets["RenderSettings"]) == 1,
            "need 1..64 meshes/materials/lights and one camera/render settings")
    cam = UsdGeom.Camera(buckets["Camera"][0])
    cfg = UsdRender.Settings(check_prim(buckets["RenderSettings"][0], "RenderSettings",
                            ["resolution", "pixelAspectRatio", "camera"]))
    children(cfg.GetPrim(), [])
    require(cfg.GetResolutionAttr().GetTypeName() == Sdf.ValueTypeNames.Int2
            and cfg.GetPixelAspectRatioAttr().GetTypeName() == Sdf.ValueTypeNames.Float
            and cfg.GetCameraRel().GetTargets() == [cam.GetPath()]
            and cfg.GetPixelAspectRatioAttr().Get() == 1
            and stage.GetMetadata("renderSettingsPrimPath") == str(cfg.GetPath())
            and cfg.GetResolutionAttr().HasAuthoredValueOpinion(),
            "explicit raster/settings camera, square pixels required")
    w, h = cfg.GetResolutionAttr().Get()
    require(16 <= w <= 8192 and 16 <= h <= 8192 and w*h <= 16_777_216, "bounded native raster")
    cache = UsdGeom.XformCache()
    check_prim(cam.GetPrim(), "Camera",
               ["projection", "verticalAperture", "horizontalAperture", "focalLength",
                "clippingRange", "horizontalApertureOffset", "verticalApertureOffset"], transforms=True)
    require(cam.GetProjectionAttr().GetTypeName() == Sdf.ValueTypeNames.Token
            and all(a.GetTypeName() == Sdf.ValueTypeNames.Float for a in
                    [cam.GetHorizontalApertureAttr(), cam.GetVerticalApertureAttr(), cam.GetFocalLengthAttr(),
                     cam.GetHorizontalApertureOffsetAttr(), cam.GetVerticalApertureOffsetAttr()])
            and cam.GetClippingRangeAttr().GetTypeName() == Sdf.ValueTypeNames.Float2,
            "standard typed camera lens required")
    camera, far = lens_data(cam, cache, w, h, mpu, scale)
    require(max(map(abs, camera["eye"])) <= 1e9 and finite(list(camera["eye"]) +
            [camera["near"], camera["sensor_height"], camera["focal_length"], far]),
            "bounded native camera")
    camera_inverse = cache.GetLocalToWorldTransform(cam.GetPrim()).GetInverse()
    far_stage = cam.GetCamera().clippingRange.max
    ids = dict(sources=[], nodes=[], materials=[], lights=[], parents={})
    scene = dict(sources=[], nodes=[], materials=[], lights=[], camera=camera)
    bindings = {}
    mat_paths = {}
    groups = []
    for path in sorted(group_paths):
        p = stage.GetPrimAtPath(path)
        groups.append(dict(source_path=path, world=matrix(cache.GetLocalToWorldTransform(p), scale)))
    provenance = dict(meshes=[], materials=[], lights=[], groups=groups,
                      camera_path=str(cam.GetPath()), settings_path=str(cfg.GetPath()))
    for p in buckets["Material"]:
        path = str(p.GetPath())
        mat_paths[path] = len(ids["materials"])
        id_ = identifier_for("mat", path)
        ids["materials"].append(id_)
        scene["materials"].append(scalar_surface(p))
        provenance["materials"].append(dict(source_path=path, native_id=id_))
    remaining = [MAX_POINTS, MAX_TRIANGLES, MAX_CORNERS, MAX_VALUES]
    for p in buckets["Mesh"]:
        path = str(p.GetPath())
        world_gf = cache.GetLocalToWorldTransform(p)
        world = matrix(world_gf, scale)
        src, info = mesh_stream(p, scale, world, world_gf, camera_inverse, far_stage, remaining)
        targets = p.GetRelationship("material:binding").GetTargets()
        require(len(targets) == 1 and str(targets[0]) in mat_paths, "direct local material binding required")
        bound, _ = UsdShade.MaterialBindingAPI(p).ComputeBoundMaterial()
        require(bound and bound.GetPath() == targets[0], "unexpected resolved material binding")
        mi = mat_paths[str(targets[0])]
        side = UsdGeom.Mesh(p).GetDoubleSidedAttr().Get()
        require(bindings.setdefault(mi, side) == side, "one material with conflicting mesh sidedness")
        scene["materials"][mi]["double_sided"] = side
        sid, nid = identifier_for("mesh", path), identifier_for("node", path)
        ids["sources"].append(sid)
        ids["nodes"].append(nid)
        scene["nodes"].append(dict(source=len(scene["sources"]), material=mi, world=world))
        scene["sources"].append(src)
        provenance["meshes"].append(dict(**info, source_id=sid, node_id=nid,
                                          material_path=str(targets[0]), world=world))
    for p in buckets["DistantLight"]:
        path = str(p.GetPath())
        check_prim(p, "DistantLight", ["inputs:angle", "inputs:normalize", "inputs:intensity",
                                      "inputs:color", "inputs:exposure"], transforms=True)
        children(p, [])
        l = UsdLux.DistantLight(p)
        require(l.GetNormalizeAttr().GetTypeName() == Sdf.ValueTypeNames.Bool
                and l.GetColorAttr().GetTypeName() == Sdf.ValueTypeNames.Color3f
                and all(a.GetTypeName() == Sdf.ValueTypeNames.Float for a in
                        [l.GetAngleAttr(), l.GetIntensityAttr(), l.GetExposureAttr()]),
                "standard typed distant light inputs required")
        require(l.GetAngleAttr().Get() == 0 and l.GetNormalizeAttr().Get()
                and l.GetIntensityAttr().HasAuthoredValueOpinion(), "normalized zero-angle distant light required")
        xf = cache.GetLocalToWorldTransform(p)
        rigid(matrix(xf, scale))
        intensity, exposure = l.GetIntensityAttr().Get(), l.GetExposureAttr().Get()
        color = list(l.GetColorAttr().Get())
        require(finite(color + [intensity, exposure]) and 0. <= intensity <= 1e9
                and -32. <= exposure <= 32. and all(0. <= v <= 1. for v in color),
                "bounded numeric scene-linear distant-light values required")
        rgb = [v * intensity * 2.**exposure for v in color]
        require(all(0. <= v <= 1e9 for v in rgb), "native light radiance bound")
        travel = xyz(xf.TransformDir(Gf.Vec3d(0., 0., -1.)).GetNormalized())
        lid = identifier_for("light", path)
        ids["lights"].append(lid)
        scene["lights"].append(dict(kind="directional", travel_direction=travel, radiance=rgb))
        provenance["lights"].append(dict(source_path=path, native_id=lid,
                                        intensity=intensity, exposure=exposure, color=color))
    result = dict(schema=SCHEMA,
        export_args=dict(path=str(target), scene=scene, ids=ids,
                         meters_per_scene_unit=meters, meters_per_unit=mpu, width=w, height=h, far=far),
        required_beauty_tags=dict(gamut_id=gamut, reference_white_nits=white),
        provenance=dict(**provenance, working_color="caller_asserted_scene_linear_numeric_no_conversion",
                        draw_order="lexical_full_prim_path", group_poses="evaluated_world_no_native_group_controls",
                        native_sdk_dependency=False))
    return result


def convert(path, digest, meters, target, gamut, white):
    path = Path(path)
    require(math.isfinite(meters) and 1e-9 <= meters <= 1e6, "bounded positive meters per native scene unit")
    require(type(gamut) is int and 0 <= gamut <= 7 and math.isfinite(white) and 1 <= white <= 10000,
            "explicit native gamut 0..7 and reference white nits 1..10000")
    target = Path(target)
    require(local_absolute_usda(target) and target != path and not target.exists() and not target.is_symlink(),
            "new absolute USDA re-export target (descriptor only)")
    data, identity = reviewed_snapshot(path, digest)
    result = convert_stage(admitted_layer(data), meters, target, gamut, white)
    final, final_identity = reviewed_snapshot(path, digest)
    require(final_identity == identity and final == data, "reviewed source changed before conversion completed")
    result["provenance"].update(input_sha256=digest, input_bytes=len(data),
                                input_path=str(path), sdk_version=list(Usd.GetVersion()))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage")
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--meters-per-scene-unit", required=True, type=float)
    parser.add_argument("--target-path", required=True, help="New re-export destination descriptor; this bridge never writes it")
    parser.add_argument("--gamut-id", required=True, type=int)
    parser.add_argument("--reference-white-nits", required=True, type=float)
    a = parser.parse_args()
    try:
        result = convert(a.stage, a.sha256, a.meters_per_scene_unit, a.target_path,
                         a.gamut_id, a.reference_white_nits)
        encoded = json.dumps(result, separators=(",", ":"), allow_nan=False)
        require(len(encoded) <= 64*1024*1024, "converted descriptor budget")
        print(encoded)
    except (AttributeError, IndexError, KeyError, OSError, OverflowError, RuntimeError,
            TypeError, ValueError, UnicodeError, Tf.ErrorException) as exc:
        print(f"foreign scene conversion refused: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

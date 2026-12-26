#!/usr/bin/env python3
"""Bake a composed USD camera to Kimo's import_camera_samples JSON arguments.

Uses Pixar's optional usd-core SDK. No mandatory Kimo runtime dependency.
Rejects nonrigid/orthographic/off-axis cameras instead of approximating.
"""
import argparse
import json
import math
import sys
from pxr import Gf, Usd, UsdGeom


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage")
    parser.add_argument("camera_prim")
    parser.add_argument("--meters-per-kimo-pixel", type=float, required=True)
    parser.add_argument("--meters-per-unit", type=float,
                        help="override source physical world scale; required if stage has no authored scale")
    parser.add_argument("--start", type=float, help="inclusive source timecode, default stage start")
    parser.add_argument("--end", type=float, help="inclusive source timecode, default stage end")
    parser.add_argument("--samples-per-timecode", type=int, default=1)
    parser.add_argument("--timecode-offset", type=float,
                        help="source timecode corresponding to timeline zero, default start")
    parser.add_argument("--replace", action="store_true")
    args = parser.parse_args()
    if not math.isfinite(args.meters_per_kimo_pixel) or args.meters_per_kimo_pixel <= 0:
        raise ValueError("positive meters-per-kimo-pixel required")
    if not 1 <= args.samples_per_timecode <= 16:
        raise ValueError("samples-per-timecode must be 1..16")
    stage = Usd.Stage.Open(args.stage, load=Usd.Stage.LoadNone)
    if not stage:
        raise ValueError("unable to open USD stage")
    camera = UsdGeom.Camera.Get(stage, args.camera_prim)
    if not camera:
        raise ValueError("camera_prim does not resolve to a loaded UsdGeomCamera")
    if args.meters_per_unit is None and not UsdGeom.StageHasAuthoredMetersPerUnit(stage):
        raise ValueError("stage units not authored; explicitly supply --meters-per-unit")
    meters_per_unit = (UsdGeom.GetStageMetersPerUnit(stage)
                       if args.meters_per_unit is None else args.meters_per_unit)
    start = stage.GetStartTimeCode() if args.start is None else args.start
    end = stage.GetEndTimeCode() if args.end is None else args.end
    offset = start if args.timecode_offset is None else args.timecode_offset
    rate = stage.GetTimeCodesPerSecond()
    if not all(math.isfinite(x) for x in (start, end, offset, rate, meters_per_unit)):
        raise ValueError("finite timecodes, positive rate and explicit source unit required")
    if rate <= 0 or meters_per_unit <= 0 or end < start or offset > start:
        raise ValueError("invalid source time/rate/unit; imported timeline must be nonnegative")
    span = (end - start) * args.samples_per_timecode
    if not math.isfinite(span) or span >= 100000:
        raise ValueError("camera sample limit 100000")
    count = math.floor(span + 1e-8) + 1
    times = [start + i / args.samples_per_timecode for i in range(count)]
    if end - times[-1] > 1e-8:
        times.append(end)
    else:
        times[-1] = end
    if len(times) > 100000:
        raise ValueError("camera sample limit 100000")
    seconds = [(t - offset) / rate for t in times]
    if (not all(math.isfinite(t) for t in seconds) or
            any(b - a <= 1e-6 for a, b in zip(seconds, seconds[1:]))):
        raise ValueError("source timecode precision/rate cannot represent distinct imported samples")
    up_axis = UsdGeom.GetStageUpAxis(stage)
    if up_axis not in ("Y", "Z"):
        raise ValueError("unsupported stage up-axis")
    # Camera-local convention is always Y-up; only rotate the scene's world
    # basis for Z-up stages. Gf row-vector matrices postmultiply the basis.
    world_basis = Gf.Matrix4d(1)
    if up_axis == "Z":
        world_basis.SetRotate(Gf.Rotation(Gf.Vec3d(1, 0, 0), -90))

    samples = []
    for t in times:
        lens = camera.GetCamera(t)
        if lens.projection != Gf.Camera.Perspective:
            raise ValueError(f"timecode {t}: only perspective cameras supported")
        if not all(math.isfinite(v) and v > 0 for v in (
                lens.focalLength, lens.horizontalAperture, lens.verticalAperture)):
            raise ValueError(f"timecode {t}: invalid focal/film gate")
        if (not math.isfinite(lens.horizontalApertureOffset) or
                not math.isfinite(lens.verticalApertureOffset) or
                abs(lens.horizontalApertureOffset / lens.horizontalAperture) > 1e-9 or
                abs(lens.verticalApertureOffset / lens.verticalAperture) > 1e-9):
            raise ValueError(f"timecode {t}: aperture offset unsupported; rectify plate or camera")
        world = UsdGeom.XformCache(Usd.TimeCode(t)).GetLocalToWorldTransform(camera.GetPrim()) * world_basis
        rows = [Gf.Vec3d(*list(world[i])[:3]) for i in range(3)]
        if (not all(math.isfinite(world[i][j]) for i in range(4) for j in range(4)) or
                any(abs(world[i][3]) > 1e-8 for i in range(3)) or
                abs(world[3][3] - 1.0) > 1e-8 or
                any(abs(Gf.Dot(a, b) - float(i == j)) > 1e-7
                    for i, a in enumerate(rows) for j, b in enumerate(rows)) or
                abs(Gf.Dot(rows[0], Gf.Cross(rows[1], rows[2])) - 1.0) > 1e-7):
            raise ValueError(f"timecode {t}: composed camera is not rigid; bake its rigid pose first")
        eye = world.ExtractTranslation()
        quat = world.ExtractRotationQuat().GetNormalized()
        samples.append({
            "timecode": t,
            "eye": list(eye),
            "orientation_wxyz": [quat.GetReal(), *quat.GetImaginary()],
            "vertical_fov_degrees": math.degrees(2 * math.atan(
                lens.verticalAperture / (2 * lens.focalLength))),
            "aspect_ratio": lens.horizontalAperture / lens.verticalAperture,
        })
    print(json.dumps({
        "samples": samples,
        "meters_per_unit": meters_per_unit,
        "meters_per_kimo_pixel": args.meters_per_kimo_pixel,
        "time_codes_per_second": rate,
        "timecode_offset": offset,
        "replace": args.replace,
    }, allow_nan=False))


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, ValueError) as exc:
        print(f"camera conversion failed: {exc}", file=sys.stderr)
        sys.exit(1)

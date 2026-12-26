"""Independent Pixar OpenUSD verification of Kimo's actual CamView outputs.

Requires usd-core installed into the Python environment, not a Kimo dependency.
Called from camera_usd.rs with the exported stage and Kimo projection references.
"""
import json
import sys

from pxr import Gf, Usd, UsdGeom, UsdRender

stage = Usd.Stage.Open(sys.argv[1])
assert stage
camera = UsdGeom.Camera(stage.GetPrimAtPath("/Camera"))
settings = UsdRender.Settings(stage.GetPrimAtPath("/Render/Settings"))
assert camera and settings
assert stage.GetTimeCodesPerSecond() == 24000 / 1001
assert stage.GetStartTimeCode() == 1001 and stage.GetEndTimeCode() == 1003
assert UsdGeom.GetStageUpAxis(stage) == "Y"
assert UsdGeom.GetStageMetersPerUnit(stage) == 1.0
assert settings.GetResolutionAttr().Get() == Gf.Vec2i(1920, 1080)
assert settings.GetCameraRel().GetTargets()[0].pathString == "/Camera"
assert stage.GetMetadata("renderSettingsPrimPath") == "/Render/Settings"
expected_times = [1001 + i / 4 for i in range(9)]
for attr in ("xformOp:translate", "xformOp:orient", "focalLength"):
    assert camera.GetPrim().GetAttribute(attr).GetTimeSamples() == expected_times
with open(sys.argv[2], encoding="utf-8") as reference_file:
    refs = json.load(reference_file)
    max_error = 0.0
    for reference in refs:
        c = camera.GetCamera(reference["frame"])
        x, y, z = reference["eye"]
        expected_eye = Gf.Vec3d(x * 0.001, -y * 0.001, -z * 0.001)
        assert (c.transform.ExtractTranslation() - expected_eye).GetLength() < 1e-12
        inverse = c.transform.GetInverse()
        fx = 1920 * c.focalLength / c.horizontalAperture
        fy = 1080 * c.focalLength / c.verticalAperture
        for point, expected in zip(reference["points"], reference["projection"]):
            x, y, z = point
            q = inverse.Transform(Gf.Vec3d(x * 0.001, -y * 0.001, -z * 0.001))
            actual = [960 + q[0] / -q[2] * fx,
                      540 - q[1] / -q[2] * fy,
                      -q[2] / 0.001]
            max_error = max(max_error, abs(actual[0] - expected[0]), abs(actual[1] - expected[1]))
            assert abs(actual[2] - expected[2]) < 1e-9, (actual, expected)
assert max_error < 0.0002, max_error
print("OpenUSD", Usd.GetVersion(), "max pixel error:", max_error)

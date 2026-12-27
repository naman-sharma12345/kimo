#!/usr/bin/env python3
"""Generate a radiance dome with ASWF OpenEXR; check actual Kimo FLOAT outputs.

All inputs are analytic test fixtures. No reference image is produced by Kimo.
"""
import argparse
import hashlib
import json
import math
import sys
from pathlib import Path

import numpy as np
import OpenEXR as exr

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples"))
from mcp_client import Kimo, KimoError

RADIANCE = np.array([65., 24., 8.])
ALBEDO = np.array([.6, .3, .1])
METAL, ROUGH = .5, .7


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def plate(x0, x1, y0, y1):
    corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    vertices = [dict(position=[x, y, 0.], normal=[0, 0, -1], uv=[0, 0],
                     tangent=[1, 0, 0, -1]) for x, y in corners]
    return dict(kind="stream", stream=dict(vertices=vertices, indices=[[0, 2, 1], [0, 3, 2]]))


def node(index, z):
    return dict(source=index, material=0,
                world=[[1., 0., 0., 0.], [0., 1., 0., 0.],
                       [0., 0., 1., z], [0., 0., 0., 1.]])


def descriptor(blocker):
    sources, nodes = [plate(-10., 10., -10., 10.)], [node(0, 4.)]
    if blocker:
        # Horizontal field at z=3 is [-.3, .3], so no primary ray sees it.
        sources.append(plate(.32, 1.58, -.5, .5))
        nodes.append(node(1, 3.))
    return dict(sources=sources, nodes=nodes,
                materials=[dict(albedo=ALBEDO.tolist(), metallic=METAL, roughness=ROUGH,
                                base=None, metal_rough=None, occlusion=None, normal=None,
                                normal_scale=1., ao_strength=1., double_sided=False)],
                lights=[], camera=dict(eye=[0., 0., 0.], pan=0., tilt=0., roll=0.,
                                       sensor_height=.2, focal_length=1., near=.1))


def reference(n):
    # Integrate the emission patch over its exact lat-long boundaries using
    # uniform theta/phi midpoints and the sin(theta) Jacobian. This differs
    # from the engine's exact-cell-overlap in cos(theta) midpoint grid.
    phi0, phi1 = math.pi / 8, 5 * math.pi / 16
    theta0, theta1 = 7 * math.pi / 16, 9 * math.pi / 16
    phi = phi0 + (phi1 - phi0) * ((np.arange(n) + .5) / n)
    theta = theta0 + (theta1 - theta0) * ((np.arange(n) + .5) / n)
    sine = np.sin(theta)[:, None]
    nl = sine * np.cos(phi)[None, :]
    nh = np.sqrt((nl + 1.) * .5)
    alpha2 = ROUGH ** 4
    d = alpha2 / (math.pi * (nh**2 * (alpha2 - 1.) + 1.)**2)
    vis = .5 / (nl + np.sqrt(nl**2 * (1. - alpha2) + alpha2))
    rgb = []
    for a, rad in zip(ALBEDO, RADIANCE):
        f0 = .04 * (1. - METAL) + METAL * a
        f = f0 + (1. - f0) * (1. - nh)**5
        brdf = (1. - METAL) * (1. - f) * a / math.pi + f * d * vis
        rgb.append(rad * np.mean(brdf * nl * sine) * (theta1-theta0) * (phi1-phi0))
    return np.asarray(rgb)


def read_rgba(path):
    with exr.File(str(path), separate_channels=True) as f:
        channels = f.channels()
        assert set(channels) == set("RGBA")
        assert all(c.pixels.dtype == np.float32 for c in channels.values())
        return np.stack([channels[k].pixels.copy() for k in "RGBA"], axis=-1)


def run(exe, out):
    out.mkdir(parents=True, exist_ok=False)
    source = out / "authored-dome.exr"
    pixels = np.zeros((16, 32, 3), dtype=np.float32)
    pixels[7:9, 18:21, :] = RADIANCE
    exr.File(dict(compression=exr.ZIPS_COMPRESSION),
             {ch: np.ascontiguousarray(pixels[..., i]) for i, ch in enumerate("RGB")}).write(str(source))
    pin = sha(source)
    result = dict(binary_sha256=sha(exe), map_sha256=pin, sdk=exr.__version__)
    with Kimo(exe=str(exe), timeout=120.) as k:
        def render(name, rotation=0., blocker=False):
            output = out / (name + ".exr")
            info = k.call("render_scene3d_linear_beauty",
                          scene=descriptor(blocker), width=9, height=9, gamut_id=0,
                          reference_white_nits=100., path=str(output),
                          options=dict(ambient_irradiance=[0., 0., 0.], pixel_grid=1),
                          environment=dict(source_path=str(source), rotation_degrees=rotation,
                                           polar_bins=128, projection="cell_latlong_y_up"))
            rgba = read_rgba(output)
            assert np.all(np.isfinite(rgba)) and np.all(rgba[..., 3] == 1.)
            result[name] = dict(sha256=sha(output), center=rgba[4, 4].tolist(), stats=info["stats"])
            return rgba

        lit = render("illuminated")
        truth = reference(1024)
        coarse = reference(512)
        assert np.max(np.abs(truth/coarse-1.)) < 1e-6
        err = np.max(np.abs(lit[4, 4, :3] / truth - 1.))
        assert err < .001, (lit[4, 4], truth, err)
        result["dense_continuous_ggx"] = dict(rgb=truth.tolist(), max_relative_error=float(err))
        backside = render("rotated", 180.)
        assert np.all(backside[..., :3] == 0.)
        assert result["rotated"]["stats"]["environment_shadow_rays"] == 0
        dark = render("shadowed", blocker=True)
        assert np.all(dark[4, 4, :3] == 0.) and result["shadowed"]["stats"]["environment_blocked_rays"] > 0
        saved = sha(out/"illuminated.exr")
        try:
            render("illuminated", 180.)
        except KimoError:
            pass
        else:
            raise AssertionError("occupied output was unexpectedly accepted")
        assert sha(source) == pin and sha(out/"illuminated.exr") == saved
    (out/"proof.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--exe", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    a = p.parse_args()
    run(a.exe.resolve(), a.out.resolve())

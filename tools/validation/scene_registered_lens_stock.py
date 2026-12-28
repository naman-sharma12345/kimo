#!/usr/bin/env python3
"""Native off-axis lens / zero-lens control and a geometric stock-plate witness.

The plate comes from a reviewed CC0 video. Its camera was not measured: this
is an authored lens match, not camera calibration recovered from photography.
"""
import argparse
import copy
import json
import math
from pathlib import Path

import numpy as np
import OpenEXR
from PIL import Image, ImageDraw, ImageFont
from scene_registered_composite_stock import display
from scene_registered_cutout_reference import matrix, uv_quad
from scene_registered_lens_reference import C, apply, calibration, inverse
from scene_registered_probe_reference import probe_file
from scene_registered_rig_stock import authored, paint
from scene_registered_sequence_reference import (
    Kimo, fname, mat, read, sha, verify_package, wordsha, write_sequence)
from scene_registered_sequence_stock import stock_frames

W, H, RATE = 240, 135, (25, 1)
BOUNDS = (-1.3125, -.3125, -.5625, .25)
DEPTH = 2.5
INK = np.array([.125, .75, .375])


def witness(a, output):
    """An isolated flat occluder whose answer requires no native ray code."""
    b = copy.deepcopy(a)
    b['output_dir'] = str(output)
    b['animation'] = {}
    b['scene'].update(sources=[uv_quad(BOUNDS)], materials=[dict(mat(), albedo=INK.tolist())],
                      nodes=[dict(source=0, material=0, world=matrix(0, 0, DEPTH))], lights=[])
    b.pop('reviewed_textures')
    b.pop('reviewed_environment')
    b['shutter'] = dict(open_offset=0, close_offset=0, denominator=1, samples=1)
    b['options']['ambient_irradiance'] = [math.pi]*3
    return b


def coverage(lens, grid):
    y, x, sy, sx = np.indices((H, W, grid, grid))
    pixels = np.stack([x+(sx+.5)/grid, y+(sy+.5)/grid], axis=-1)
    normalized = (inverse(lens, pixels)-[lens['cx_px'], lens['cy_px']])/lens['focal_px']
    x, y = np.moveaxis(normalized*DEPTH, -1, 0)
    x0, x1, y0, y1 = BOUNDS
    covered = (x > x0) & (x < x1) & (y > y0) & (y < y1)
    return covered.sum(axis=(2, 3))


def panel(out, plate, pinhole, calibrated, report):
    canvas = Image.new('RGB', (1200, 820), '#13232d')
    draw = ImageDraw.Draw(canvas)
    def text(x, y, caption, size, color='#ebf1f5'):
        font = ImageFont.load_default(size=size)
        draw.text((x,y), caption, fill=color, font=font)
    def view(image, x, y, size):
        canvas.paste(display(image).resize(size, Image.Resampling.LANCZOS), (x,y))
    text(30, 19, 'One photograph, two virtual cameras', 37)
    text(30, 72, 'Actual native CGI, no warp of the original aerial plate.', 23, '#8ce5d4')
    view(plate, 30, 116, (550, 310)); view(calibrated, 620, 116, (550, 310))
    text(30, 437, 'Reviewed CC0 plate', 23)
    text(620, 437, 'Articulated manta through the authored lens', 22)
    crop = np.s_[31:106, 32:189]
    view(pinhole[crop], 30, 487, (376, 180))
    view(calibrated[crop], 427, 487, (376, 180))
    text(30, 676, 'Pinhole control, same crop', 19)
    text(427, 676, 'Calibrated camera, same crop', 19)
    text(836, 504, f"{report['timeline']['timeline_exact_bit_words']:,}", 41, '#8ce5d4')
    text(837, 566, 'FLOAT32 words preserved', 20)
    text(837, 596, 'on native timeline replay', 20)
    text(30, 743, 'bellergy / CC0 footage. Lens, receiver, light and 3D models are authored, not measured from the source.', 18)
    text(30, 778, 'Original EXRs are scene-linear. Enlargements are for display only.', 17, '#b0c3d0')
    canvas.save(out/'native-original-raster-lens-panel.png')


def run(exe, stock, out):
    out.mkdir(parents=True, exist_ok=False)
    original_video = sha(stock)
    plates = stock_frames(stock, W, H)
    source = out/'reviewed-original'
    manifest, digest = write_sequence(source, plates, first=0, rate=RATE)
    tex = paint(out)
    dome = np.zeros((8,16,3), 'f4')
    dome[4:6,8:10] = [9.,5.5,3.5]
    dome[4:6,4:6] = [2.7,6.,13.]
    probe = probe_file(out/'dome.exr', dome, 4, 8.5)
    old = authored(source, digest, out/'pinhole', tex, probe)
    camera = old['scene']['camera']
    lens = calibration(W, H, H*(camera['focal_length']/camera['sensor_height']))
    args = apply(dict(old, output_dir=str(out/'calibrated')), lens)
    witness_args = witness(args, out/'witness')
    with Kimo(exe=str(exe), timeout=300.) as k:
        result = k.call(C, **args)
        images, replay = verify_package(k, result, out/'calibrated', plates, manifest, first=0, rate=RATE)
        k.call(C, **old)
        ref = k.call(C, **witness_args)
    assert replay['timeline_exact_bit_words'] == W*H*4*len(plates)
    stats = result['calibrated_lens_stats']
    assert stats['stored_samples'] == W*H*4 and stats['max_inverse_error_bound_px'] <= 1e-7
    assert json.loads((out/'calibrated'/'provenance.json').read_text())['calibrated_lens'] == lens
    grid = args['options']['pixel_grid']
    count = coverage(lens, grid)
    assert (count == 0).sum() > W*H//2 and ((count > 0) & (count < grid*grid)).sum() > 15
    pin = []
    frames = []
    for i, (image, plate) in enumerate(zip(images, plates)):
        pin.append(read(out/'pinhole'/fname(i), i, RATE))
        geometry = read(out/'witness'/fname(i), i, RATE)
        fraction = count[...,None]/(grid*grid)
        expected = (plate[...,:3].astype(float)*(1-fraction)+INK*fraction).astype('f4')
        np.testing.assert_allclose(geometry[...,:3], expected, rtol=0., atol=1.5e-7)
        np.testing.assert_array_equal(geometry[count==0].view('u4'), plate[count==0].view('u4'))
        assert ref['frame_stats'][i]['stats']['foreground_subsamples'] == int(count.sum())
        same = np.all(image.view('u4') == plate.view('u4'), axis=-1)
        delta = np.max(np.abs(image.astype(float)-pin[i]), axis=-1)
        native = result['frame_stats'][i]['stats']
        assert same.sum() == native['unchanged_pixels'] and same.sum() > W*H//2
        assert (delta > .005).sum() > 250 and native['receiver_blocked_rays'] > 0
        assert sha(source/fname(i)) == manifest['frames'][i]['sha256']
        frames.append(dict(frame=i, unchanged_original_pixels=int(same.sum()),
            distinct_from_pinhole=int((delta>.005).sum()), max_pinhole_difference=float(delta.max()),
            original_pixel_witness_untouched=int((count==0).sum()), geometric_witness_max_error=float(
                np.max(np.abs(geometry[...,:3].astype(float)-expected))),
            raw_straight_rgba_words_sha256=wordsha(image), native_stats=native))
    assert sha(stock) == original_video and sha(source/'manifest.json') == digest
    report = dict(binary_sha256=sha(exe), sdk=OpenEXR.__version__, calibration=lens, lens_stats=stats,
        source='bellergy, CC0 1.0', stock_page='https://commons.wikimedia.org/wiki/File:Aerial_Shot_Of_Sea_With_Speedboat.webm',
        stock_original_sha256='54ae5e5fc70a655c78605ff5e4d3570dc16f136af60baaa6d64a78733b36cacb',
        stock_derivative_sha256=original_video, calibration_provenance='authored, not estimated from this photograph',
        input_manifest_sha256=digest, frames=frames, timeline=replay)
    panel(out, plates[1], pin[1], images[1], report)
    (out/'proof.json').write_text(json.dumps(report, indent=2)+'\n')
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    for name in ('exe', 'stock', 'out'):
        p.add_argument('--'+name, type=Path, required=True)
    a = p.parse_args()
    run(a.exe.resolve(), a.stock.resolve(), a.out.resolve())

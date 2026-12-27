"""Generate an independent deep-ID collision plate, or verify native outputs.

Requires the official OpenEXR Python SDK and NumPy (fixture generation only).
In verify mode, expects native keep.exr, remove.exr and mattes.exr in DIR.
"""
import argparse
from pathlib import Path

import numpy as np
import OpenEXR as exr

HERO = 0x80000001FFFFFFFF
PROP = 0x80000002FFFFFFFF    # same low word as HERO
EDGE = 0x80000001FFFFFFFE    # collapses to HERO if compared as binary64
# Original *storage* order differs from depth order. Colors are associated.
GRID = [[(PROP, 2, (0, 1, 0, 1)), (HERO, 1, (0.5, 0, 0, 0.5))],
        [(EDGE, 1, (0, 0, 1, 1)), (HERO, 2, (1, 0, 0, 1))], []]


def generate(path):
    chans = {}
    for name, dtype, value in [
        ('id.low', np.uint32, lambda i, z, c: i & 0xffffffff),
        ('id.high', np.uint32, lambda i, z, c: i >> 32),
        ('Z', np.float32, lambda i, z, c: z),
        ('R', np.float32, lambda i, z, c: c[0]),
        ('G', np.float16, lambda i, z, c: c[1]),
        ('B', np.float32, lambda i, z, c: c[2]),
        ('A', np.float32, lambda i, z, c: c[3]),
    ]:
        a = np.empty((1, 3), dtype=object)
        for x, pixel in enumerate(GRID):
            a[0, x] = np.array([value(*s) for s in pixel], dtype=dtype) if pixel else None
        chans[name] = exr.Channel(name, a, 1, 1, name.startswith('id.'))
    exr.File({'type': exr.deepscanline, 'compression': exr.NO_COMPRESSION,
              'colorInteropID': 'lin_rec709_scene'}, chans).write(str(path))


def verify_source(path):
    with exr.File(str(path), separate_channels=True) as f:
        for x, pixel in enumerate(GRID):
            lo = f.channels()['id.low'].pixels[0, x]
            hi = f.channels()['id.high'].pixels[0, x]
            if not pixel:
                assert lo is None and hi is None
                continue
            assert lo.dtype == hi.dtype == np.uint32
            assert [(int(h) << 32) | int(l) for h, l in zip(hi, lo)] == [s[0] for s in pixel]
    assert float(HERO) == float(EDGE) and HERO != EDGE


def verify(source, directory):
    verify_source(source)
    with exr.File(str(source), separate_channels=True) as original:
        for mode in ('keep', 'remove'):
            with exr.File(str(directory / (mode + '.exr')), separate_channels=True) as changed:
                assert changed.channels().keys() == original.channels().keys()
                for name, c in original.channels().items():
                    q = changed.channels()[name]
                    assert c.type() == q.type() and c.pLinear == q.pLinear
                    for x, pixel in enumerate(GRID):
                        a, b = c.pixels[0, x], q.pixels[0, x]
                        if not pixel:
                            assert a is None and b is None
                            continue
                        expected = a.copy()
                        for j, (i, _, _) in enumerate(pixel):
                            if name in ('R','G','B','A') and (i == HERO) == (mode == 'remove'):
                                expected[j] = 0
                        assert a.dtype == b.dtype and a.shape == b.shape
                        assert b.tobytes() == expected.tobytes(), (mode, name, x)
            # Verify native flattened optical consequence, not just sample words.
            with exr.File(str(directory / (mode + '_flat.exr')), separate_channels=True) as flat:
                for x, pixel in enumerate(GRID):
                    rgb, alpha, trans = np.zeros(3), 0., 1.
                    for i, _, c in sorted(pixel, key=lambda s: s[1]):
                        if (i == HERO) != (mode == 'keep'):
                            continue
                        rgb += trans * np.asarray(c[:3])
                        alpha += trans * c[3]
                        trans *= 1. - c[3]
                    got = [flat.channels()[n].pixels[0, x] for n in ('R','G','B','A')]
                    np.testing.assert_array_equal(got, [*rgb, alpha])
    with exr.File(str(directory / 'mattes.exr'), separate_channels=True) as out:
        for name, expected in [('hero', [.5, 0, 0]), ('prop', [.5, 0, 0]), ('edge', [0, 1, 0])]:
            np.testing.assert_array_equal(out.channels()[name].pixels[0], expected)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('source', type=Path)
    p.add_argument('--generate', action='store_true')
    p.add_argument('--verify', type=Path, metavar='DIR')
    args = p.parse_args()
    if args.generate:
        generate(args.source)
    verify_source(args.source)
    if args.verify:
        verify(args.source, args.verify)

#!/usr/bin/env python3
"""Generate ordinary EXR still fixtures with independent ASWF OpenEXR SDK.

Requires OpenEXR 3.5+ and NumPy. No fixture is authored by Kimo's codec.
All values are exactly binary-representable; both tile boundaries and
incomplete edge tiles matter. Alpha is explicitly straight.
"""
from pathlib import Path
import hashlib
import OpenEXR as exr
import numpy as np

DIR = Path(__file__).resolve().parents[2] / 'crates/kimo-core/tests/fixtures/exr'
W, H = 300, 270

def pattern():
    y,x=np.indices((H,W), dtype=np.int32)
    rgb = {
        'R':((x%31-15)/8 + (x//256)*2 + (y//256)*4).astype(np.float32),
        'G':(2+(y%53)/16+(x//256)*4+(y//256)*8).astype(np.float32),
        'B':((x%17-y%19)/32).astype(np.float16),
        'A':(((x+y)%5)/4).astype(np.float32),
    }
    return rgb

def main():
    DIR.mkdir(parents=True,exist_ok=True)
    tiles=exr.TileDescription(); tiles.xSize=tiles.ySize=256; tiles.mode=exr.ONE_LEVEL; tiles.roundingMode=exr.ROUND_DOWN
    rgb=pattern(); path=DIR/'sdk-straight-piz-4tiles.exr'
    hdr={'type':exr.tiledimage, 'tiles':tiles, 'compression':exr.PIZ_COMPRESSION,
         'lineOrder':exr.RANDOM_Y, 'kimoAlphaMode':'straight', 'comments':'ASWF SDK fixture; exact straight RGBA, no implicit color transform.'}
    exr.File(hdr,rgb).write(str(path))
    with exr.File(str(path),separate_channels=True) as f:
        assert f.header()['compression']==exr.PIZ_COMPRESSION and f.header()['tiles'].mode==exr.ONE_LEVEL
        for key, arr in pattern().items():
            assert np.array_equal(f.channels()[key].pixels,arr), key
    print(path, path.stat().st_size, hashlib.sha256(path.read_bytes()).hexdigest(), 'SDK exact', W*H, 'pixels')

if __name__=='__main__': main()

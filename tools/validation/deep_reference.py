"""Generate tiny independent deep-EXR acceptance fixtures using ASWF's Python SDK.
Pass --verify OUTPUT_DIR to decode the files created by Kimo and check numeric results.
Requires OpenEXR>=3.3 and numpy; not required by the engine.
"""
import argparse
from pathlib import Path
import numpy as np
import OpenEXR as exr

# Per sample: front, back, associated R,G,B,A. There are empty pixels, genuine
# volume/point intersections, coincident surfaces, emission and negative HDR.
A = [[[(1,3,3,-1.5,0,.75)], [(4,4,1,0,0,.5)], []],
     [[(2,2,-4,6,0,0)], [], [(6,6,1,0,0,1),(1,1,0,2,0,.5)]]]
B = [[[(2,2,0,0,8,1)], [(4,4,0,0,2,.5)], []],
     [[], [(3,5,2,0,0,.75),(4,6,0,0,4,.75)], []]]
NAMES = ('Z','ZBack','R','G','B','A')

def make(path, grid, compression):
    chans = {}
    for k,name in enumerate(NAMES):
        out=np.empty((2,3), dtype=object)
        for y,row in enumerate(grid):
            for x,pixel in enumerate(row):
                out[y,x]=np.array([s[k] for s in pixel],dtype=np.float16 if name=='G' else np.float32) if pixel else None
        chans[name]=out
    hdr={'compression':compression,'type':exr.deepscanline,
         'dataWindow':(np.array([-2,3],np.int32),np.array([0,4],np.int32)),
         'displayWindow':(np.array([-4,0],np.int32),np.array([1,5],np.int32)),
         'worldToCamera':np.eye(4,dtype=np.float32),
         'worldToNDC':np.diag([2,2,1,1]).astype(np.float32),
         'colorInteropID':'lin_rec709_scene'}
    exr.File(hdr,chans).write(str(path))

def verify(base):
    for name in ('merged','flat','held'):
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            assert tuple(f.header()['dataWindow'][0])==(-2,3)
            assert tuple(f.header()['displayWindow'][0])==(-4,0)
            np.testing.assert_array_equal(f.header()['worldToCamera'],np.eye(4))
            assert f.header()['colorInteropID']=='lin_rec709_scene'
            if name=='merged':
                assert f.header()['type']==exr.deepscanline
                np.testing.assert_array_equal(f.channels()['Z'].pixels[0,0],[1,2,2])
                np.testing.assert_array_equal(f.channels()['ZBack'].pixels[0,0],[2,2,3])
            else:
                assert f.header()['type']==exr.scanlineimage
                p=np.stack([f.channels()[k].pixels for k in 'RGBA'],axis=-1)
                expect=([2,-1,4,1] if name=='flat' else [2,-1,0,.5])
                np.testing.assert_allclose(p[0,0],expect,atol=1e-6)
                expect=([.75,0,1.5,.75] if name=='flat' else [.75,0,0,.375])
                np.testing.assert_allclose(p[0,1],expect,atol=1e-6)
                np.testing.assert_array_equal(p[1,0],[-4,6,0,0])
                np.testing.assert_array_equal(p[0,2],[0,0,0,0])
                # B's first half transmits 1/2; the coincident half-slabs
                # transmit 1/4; B's last half again transmits 1/2.
                expect=([4/3+.5,0,1+1/3,.9375] if name=='flat' else [0,0,0,0])
                np.testing.assert_allclose(p[1,1],expect,atol=1e-6)
    print('official OpenEXR SDK deep/flat sample and metadata checks passed')

if __name__=='__main__':
    p=argparse.ArgumentParser(); g=p.add_mutually_exclusive_group(required=True)
    g.add_argument('--generate',type=Path);g.add_argument('--verify',type=Path)
    args=p.parse_args()
    if args.generate:
        make(args.generate/'beauty.exr',A,exr.NO_COMPRESSION)
        make(args.generate/'matte.exr',B,exr.ZIPS_COMPRESSION)
        # Common point-only format (no explicit ZBack), with compressed count
        # table and an empty scanline in a non-empty file.
        pts={}
        for k,v in zip(('R','G','B','A','Z'),(-3,4,6,1e-20,3)):
            ar=np.empty((2,64),dtype=object)
            for x in range(64): ar[0,x]=np.array([v],dtype=np.float32)
            pts[k]=ar
        exr.File({'compression':exr.ZIPS_COMPRESSION,'type':exr.deepscanline},pts).write(str(args.generate/'points.exr'))
    else: verify(args.verify)

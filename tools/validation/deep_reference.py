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

def make_part(grid, compression, origin=(-2,3), names=None, part_name=None):
    chans = {}
    h,w=len(grid),len(grid[0])
    for k,name in enumerate(NAMES):
        if names is not None and name not in names: continue
        out=np.empty((h,w), dtype=object)
        for y,row in enumerate(grid):
            for x,pixel in enumerate(row):
                out[y,x]=np.array([s[k] for s in pixel],dtype=np.float16 if name=='G' else np.float32) if pixel else None
        chans[name]=out
    hdr={'compression':compression,'type':exr.deepscanline,
         'dataWindow':(np.array(origin,np.int32),np.array((origin[0]+w-1,origin[1]+h-1),np.int32)),
         'displayWindow':(np.array([-4,0],np.int32),np.array([1,5],np.int32)),
         'worldToCamera':np.eye(4,dtype=np.float32),
         'worldToNDC':np.diag([2,2,1,1]).astype(np.float32),
         'colorInteropID':'lin_rec709_scene'}
    if names is not None and 'R' not in names: del hdr['colorInteropID']
    return exr.Part(hdr,chans,part_name or '')
def make(path,grid,compression):
    exr.File([make_part(grid,compression)]).write(str(path))
def make_multipart(path):
    preview=exr.Part({'compression':exr.ZIP_COMPRESSION,'type':exr.scanlineimage,
                      'displayWindow':(np.array([-4,0],np.int32),np.array([1,5],np.int32))},
                     {'inspection.ID':np.array([[1000,2000,3000]],dtype=np.uint32)},'object IDs (flat)')
    matte_grid=[[[ (2,2,0,0,0,1)],[(5,5,0,0,0,.5)],[],[]],
                [[],[],[(0,0,0,0,0,.25)],[(1,1,0,0,0,1)]]]
    parts=[preview,make_part(A,exr.ZIPS_COMPRESSION,part_name='deep beauty'),
           make_part(B,exr.NO_COMPRESSION,(-1,2),part_name='deep fog'),
           make_part(matte_grid,exr.RLE_COMPRESSION,names=['A','Z','ZBack'],part_name='alpha-only set')]
    exr.File(parts).write(str(path))

def verify_multipart(base):
    expected = np.array([
        [[0,0,0,0],[0,0,8,1],[0,0,2,.5],[0,0,0,0]],
        [[3,-1.5,0,.75],[1,0,0,.5],[11/6,0,4/3,.9375],[0,0,0,0]],
        [[-4,6,0,0],[0,0,0,0],[.5,2,0,1],[0,0,0,0]]
    ],dtype=np.float32)
    held = np.array([
        [[2,-1,0,.5],[1,0,0,.5],[0,0,0,0],[0,0,0,0]],
        [[-4,6,0,0],[0,0,0,0],[.375,1.5,0,.75],[0,0,0,0]]
    ],dtype=np.float32)
    for name,want,origin in [('flat',expected,(-2,2)),('held',held,(-2,3))]:
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            assert tuple(f.header()['dataWindow'][0])==origin
            assert tuple(f.header()['displayWindow'][0])==(-4,0)
            np.testing.assert_array_equal(f.header()['worldToCamera'],np.eye(4))
            assert f.header()['colorInteropID']=='lin_rec709_scene'
            px=np.stack([f.channels()[c].pixels for c in 'RGBA'],axis=-1)
            np.testing.assert_allclose(px,want,atol=1e-6)
    with exr.File(str(base/'merged.exr'),separate_channels=True) as f:
        assert f.header()['type']==exr.deepscanline
        assert tuple(f.header()['dataWindow'][0])==(-2,2)
        assert f.channels()['Z'].pixels[0,0] is None
        np.testing.assert_array_equal(f.channels()['Z'].pixels[0,1],[2])
        np.testing.assert_array_equal(f.channels()['Z'].pixels[1,2],[3,4,5])
    print('official SDK verified selected multipart global windows, tidy depth intervals and alpha-only holdout')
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
    g.add_argument('--generate',type=Path);g.add_argument('--verify',type=Path);g.add_argument('--verify-multipart',type=Path)
    args=p.parse_args()
    if args.generate:
        make_multipart(args.generate/'multipart.exr')
        make(args.generate/'beauty.exr',A,exr.NO_COMPRESSION)
        make(args.generate/'matte.exr',B,exr.ZIPS_COMPRESSION)
        exr.File([make_part(B,exr.NO_COMPRESSION,(16384,3))]).write(str(args.generate/'distant.exr'))
        # Common point-only format (no explicit ZBack), with compressed count
        # table and an empty scanline in a non-empty file.
        pts={}
        for k,v in zip(('R','G','B','A','Z'),(-3,4,6,1e-20,3)):
            ar=np.empty((2,64),dtype=object)
            for x in range(64): ar[0,x]=np.array([v],dtype=np.float32)
            pts[k]=ar
        for suffix,compression in [('points',exr.ZIPS_COMPRESSION),('points_rle',exr.RLE_COMPRESSION)]:
            exr.File({'compression':compression,'type':exr.deepscanline},pts).write(str(args.generate/(suffix+'.exr')))
    elif args.verify_multipart: verify_multipart(args.verify_multipart)
    else: verify(args.verify)

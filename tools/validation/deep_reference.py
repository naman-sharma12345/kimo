"""Generate tiny independent deep-EXR acceptance fixtures using ASWF's Python SDK.
Pass --verify, --verify-multipart, --verify-tiled, --verify-routed, --verify-stack, --verify-subset, --verify-color, --verify-raw, --verify-join, --verify-density, --verify-visibility, --verify-id-mattes, --verify-contributions, --verify-contribution-cancel, --verify-id-mask, --verify-zips-output or --verify-assembly OUTPUT_DIR to decode Kimo output and check numeric results.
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

# Unequal tile dimensions, clipped right and bottom edges, negative origin,
# repeated rows, unsorted depths and genuinely empty pixels. Point samples
# allow an independent exact front-to-back oracle for each pixel.
TILE_ORIGIN=(-4,3)
TILE_DISPLAY=((-6,-2),(4,9))
def tile_grid(h,w,other=False):
    grid=[]
    for y in range(h):
        row=[]
        for x in range(w):
            k=(y*3+x*5)%4
            samples=[]
            for i in range(k):
                a=(0.,.25,.5,1.)[(x+y+i+int(other))%4]
                z=float((10 if other else 1)+2*(k-i)+((x+y)%2))
                rgb=((x+1)*(.5 if other else 2.)+i,-(y+1)*.5,3.-i)
                samples.append((z,z,*rgb,a))
            row.append(samples)
        grid.append(row)
    return grid

def tiled_part(grid,origin,compression,tile,part_name='',names=None,order=None):
    h,w=len(grid),len(grid[0]); channels={}
    for i,n in enumerate(NAMES):
        if names is not None and n not in names: continue
        a=np.empty((h,w),dtype=object)
        for y in range(h):
            for x in range(w):
                a[y,x]=np.array([s[i] for s in grid[y][x]],dtype=np.float16 if n=='G' else np.float32) if grid[y][x] else None
        channels[n]=a
    hdr={'type':exr.deeptile if tile else exr.deepscanline,
         'compression':compression,
         'dataWindow':(np.array(origin,np.int32),np.array((origin[0]+w-1,origin[1]+h-1),np.int32)),
         'displayWindow':tuple(np.array(v,np.int32) for v in TILE_DISPLAY),
         'worldToCamera':np.eye(4,dtype=np.float32),
         'worldToNDC':np.diag([2,2,1,1]).astype(np.float32)}
    if names is None: hdr['colorInteropID']='lin_rec709_scene'
    if tile:
        td=exr.TileDescription();td.xSize,td.ySize=tile
        td.mode=exr.ONE_LEVEL;td.roundingMode=exr.ROUND_DOWN
        hdr['tiles']=td
    if order is not None: hdr['lineOrder']=order
    return exr.Part(hdr,channels,part_name)

def tile_mask_grid():
    return [[([(2.,2.,0.,0.,0.,a)] if a else [])
             for x in range(5) for a in [(0.,.25,.5,1.)[(x+y)%4]]] for y in range(4)]
def make_tiled(base):
    a=tile_grid(5,7); b=tile_grid(4,5,True)
    for name,codec,ts,order in [
        ('tiles_none',exr.NO_COMPRESSION,(3,2),exr.INCREASING_Y),
        ('tiles_rle',exr.RLE_COMPRESSION,(7,3),exr.DECREASING_Y),
        ('tiles_zip',exr.ZIPS_COMPRESSION,(4,3),exr.INCREASING_Y),
        ('tiles_scanline',exr.ZIPS_COMPRESSION,None,exr.INCREASING_Y)]:
        exr.File([tiled_part(a,TILE_ORIGIN,codec,ts,order=order)]).write(str(base/(name+'.exr')))
    # Different data and tile origin; a holdout does not carry scene RGB tags.
    mask=tiled_part(tile_mask_grid(),(-2,2),exr.RLE_COMPRESSION,(2,3),'deep matte',names=['A','Z','ZBack'])
    td=exr.TileDescription();td.xSize=2;td.ySize=3
    flat=exr.Part({'type':exr.tiledimage,'tiles':td,'compression':exr.ZIP_COMPRESSION,
                   'displayWindow':tuple(np.array(v,np.int32) for v in TILE_DISPLAY)},
                  {'subject.ID':np.arange(15,dtype=np.uint32).reshape(3,5)},'flat tiled IDs')
    exr.File([flat,tiled_part(a,TILE_ORIGIN,exr.ZIPS_COMPRESSION,(3,2),'deep tiled beauty'),
              tiled_part(b,(-2,2),exr.ZIPS_COMPRESSION,None,'deep scanline fill'),mask]).write(str(base/'tiles_multipart.exr'))

def point_flat(samples):
    out=np.zeros(4,np.float64);t=1.
    for z,back,r,g,b,a in sorted(samples):
        out+=t*np.array([r,g,b,a]);t*=1-a
    return out

def verify_tiled(base):
    a=tile_grid(5,7);b=tile_grid(4,5,True);mask=tile_mask_grid()
    expected=np.zeros((6,7,4),np.float32);held=np.zeros_like(expected)
    for y in range(6):
        for x in range(7):
            beauty=a[y-1][x] if y>=1 else []
            second=b[y][x-2] if y<4 and x>=2 else []
            expected[y,x]=point_flat(beauty+second)
            m=mask[y][x-2] if y<4 and x>=2 else []
            held[y,x]=point_flat(beauty)*(1.-(m[0][5] if m else 0.))
    for f,want,origin in [('flat',expected,(-4,2)),('held',held,(-4,2))]:
        with exr.File(str(base/(f+'.exr')),separate_channels=True) as z:
            assert tuple(z.header()['dataWindow'][0])==origin
            assert tuple(z.header()['displayWindow'][0])==TILE_DISPLAY[0]
            assert z.header()['colorInteropID']=='lin_rec709_scene'
            arr=np.stack([z.channels()[c].pixels for c in 'RGBA'],axis=-1)
            np.testing.assert_allclose(arr,want,atol=2e-6)
    # A true tiled output, reopened with the independent SDK. Every stored
    # depth and associated RGBA sample must match the sorted source samples,
    # not just their final flat appearance.
    with exr.File(str(base/'merged.exr'),separate_channels=True) as f:
        assert f.header()['type']==exr.deeptile
        assert tuple(f.header()['dataWindow'][0])==(-4,2)
        assert f.header()['tiles'].xSize==3 and f.header()['tiles'].ySize==4
        for y in range(6):
            for x in range(7):
                beauty=a[y-1][x] if y>=1 else []
                second=b[y][x-2] if y<4 and x>=2 else []
                samples=sorted(beauty+second)
                for k,name in enumerate(NAMES):
                    got=f.channels()[name].pixels[y,x]
                    if not samples: assert got is None
                    else: np.testing.assert_allclose(got,[p[k] for p in samples],atol=2e-6)
    print("official SDK verified all real tiled output samples, clipped tiles, merged display registration and flat/held results")

CHROMA=(.64,.33,.30,.60,.15,.06,.3127,.329)
def shot_time():
    t=exr.TimeCode();t.hours=1;t.minutes=2;t.seconds=3;t.frame=4
    return t
def routed_part(grid,name,matte=False,share_chroma=False,share_time=False,tile=None):
    p=make_part(grid,exr.ZIPS_COMPRESSION,part_name=name)
    channels={k:p.channels[k].pixels for k in ('Z','ZBack')}
    h,w=len(grid),len(grid[0])
    for i,key in enumerate(NAMES):
        if key not in 'RGBA':continue
        if matte and key!='A':continue
        pixels=np.empty((h,w),dtype=object)
        for y,row in enumerate(grid):
            for x,samples in enumerate(row):
                pixels[y,x]=np.array([s[i] for s in samples],dtype=np.float16 if key=='G' else np.float32) if samples else None
        channels[('coverage.' if matte else 'beauty.')+key]=pixels
        if not matte:
            doubled=np.empty((h,w),dtype=object)
            for y in range(h):
                for x in range(w):
                    v=pixels[y,x]
                    doubled[y,x]=(v.copy() if key=='A' else v*2) if v is not None else None
            channels['lighting.'+key]=doubled
    # Unselected data are deliberately not beauty. UINT hashes are beyond
    # exact float32 integer representation, and a utility channel uses NaN.
    for j in range(26):
        ar=np.empty((h,w),dtype=object)
        for y,row in enumerate(grid):
            for x,samples in enumerate(row):
                ar[y,x]=(np.array([0xffffffff]*len(samples),dtype=np.uint32) if j==0 else
                         np.array([np.nan if j==1 else j]*len(samples),dtype=np.float32)) if samples else None
        chname='object.ID' if j==0 else 'utility.nan' if j==1 else 'extra.%02d'%j
        channels[chname]=ar
    hdr=dict(p.header)
    if matte:hdr.pop('colorInteropID',None)
    if share_chroma:hdr['chromaticities']=CHROMA
    if share_time:hdr['timeCode']=shot_time()
    if tile:
        td=exr.TileDescription();td.xSize,td.ySize=tile
        hdr['type']=exr.deeptile;hdr['tiles']=td
    return exr.Part(hdr,channels,name)
def make_routed(base):
    # Optional shared metadata is deliberately written on only some parts;
    # OpenEXR semantics inherit it for the selected beauty where absent.
    header={'type':exr.scanlineimage,'compression':exr.NO_COMPRESSION,
            'displayWindow':(np.array([-4,0],np.int32),np.array([1,5],np.int32)),
            'chromaticities':CHROMA,'timeCode':shot_time()}
    # A normal tiled sibling is also allowed, but this first header only
    # carries shared registration and an unrelated flat ID.
    refs=exr.Part(header,{'preview.ID':np.array([[42]],dtype=np.uint32)},'flat reference')
    parts=[refs,routed_part(A,'layered beauty'),routed_part(B,'layered fill',share_chroma=True),
           routed_part(B,'layered holdout',matte=True,share_time=True)]
    exr.File(parts).write(str(base/'layered_deep.exr'))
    tiled=[exr.Part(header,{'preview.ID':np.array([[42]],dtype=np.uint32)},'flat reference'),
           routed_part(A,'layered beauty',tile=(2,2)),
           routed_part(B,'layered fill',share_chroma=True),
           routed_part(B,'layered holdout',matte=True,share_time=True,tile=(2,1))]
    exr.File(tiled).write(str(base/'layered_deep_tiles.exr'))
# Original 3-beauty + 2-matte multiset, NOT premerged pairwise. The
# perfectly coincident opaque colors in pixel (0,0) make a pairwise rewrite
# visibly wrong. Signed emissive points and a volume spanning two different
# occluder depths are independent closed-form analytic cases.
STACK = [
    [[[(4,4,3,0,0,1)],[(1,1,4,-2,0,0)],[(1,3,3,-1.5,0,.75)]],
     [[],[(1,2,1,0,0,.5)],[]]],
    [[[(4,4,0,6,0,1)],[(3,3,-1,0,2,0)],[(4,4,0,0,8,1)]],
     [[],[(1,2,0,2,0,.5)],[]]],
    [[[(4,4,0,0,9,1)],[(5,5,0,3,0,0)],[]],
     [[],[(1,2,0,0,3,.5)],[]]],
    [[[],[(2,2,0,0,0,.5)],[(2,2,0,0,0,.5)]],[[],[],[]]],
    [[[],[(4,4,0,0,0,.25)],[(3.5,3.5,0,0,0,.25)]],[[],[],[]]],
]
STACK_FLAT=np.array([
    [[1,2,3,1],[3,1,2,0],[3,-1.5,2,1]],
    [[0,0,0,0],[7/12,7/6,7/4,.875],[0,0,0,0]],
],np.float32)
STACK_HELD=np.array([
    [[1,2,3,1],[3.5,-.875,1,0],[2.5,-1.25,.75,.71875]],
    [[0,0,0,0],[7/12,7/6,7/4,.875],[0,0,0,0]],
],np.float32)
def make_stack(base):
    parts=[]
    for i,grid in enumerate(STACK):
        names=['A','Z','ZBack'] if i>=3 else None
        # Mixed storage, no requirement to share tile size or compression.
        p=make_part(grid,[exr.ZIPS_COMPRESSION,exr.NO_COMPRESSION,
                         exr.RLE_COMPRESSION,exr.ZIPS_COMPRESSION,
                         exr.NO_COMPRESSION][i],names=names,
                    part_name=('beauty' if i<3 else 'holdout')+str(i))
        hdr=dict(p.header)
        if i in (0,3):
            td=exr.TileDescription();td.xSize,td.ySize=(2,1) if i==0 else (3,2)
            hdr['type']=exr.deeptile;hdr['tiles']=td
        # Entirely optional color tags are not present on the mattes.
        if i<3: hdr['chromaticities']=CHROMA
        parts.append(exr.Part(hdr,{k:v.pixels for k,v in p.channels.items()},p.name()))
    exr.File(parts).write(str(base/'stack.exr'))
    tagged=[]
    for p in parts:
        hdr=dict(p.header);hdr['timeCode']=shot_time()
        tagged.append(exr.Part(hdr,{k:v.pixels for k,v in p.channels.items()},p.name()))
    exr.File(tagged).write(str(base/'stack_tagged.exr'))
def verify_stack(base):
    # Direct Kimo output and deep-then-flat output must agree within the one
    # extra float32 storage rounding. Holdout integration is separate.
    for n,expected in [('flat',STACK_FLAT),('from_merged',STACK_FLAT),('held',STACK_HELD)]:
        with exr.File(str(base/(n+'.exr')),separate_channels=True) as f:
            assert f.header()['type']==exr.scanlineimage
            assert tuple(f.header()['dataWindow'][0])==(-2,3)
            assert tuple(f.header()['displayWindow'][1])==(1,5)
            np.testing.assert_allclose(f.header()['chromaticities'],CHROMA,atol=1e-7)
            np.testing.assert_allclose(np.stack([f.channels()[c].pixels for c in 'RGBA'],-1),expected,atol=2e-6,rtol=0)
    with exr.File(str(base/'merged.exr'),separate_channels=True) as f:
        assert f.header()['type']==exr.deeptile
        assert f.header()['tiles'].xSize==2 and f.header()['tiles'].ySize==1
        # Tidy merged physical depth samples, including three coincident
        # opaque originals resolved exactly once as one averaged sample.
        expected=[
            [[(4,4,1,2,3,1)],STACK[0][0][1]+STACK[1][0][1]+STACK[2][0][1],
             STACK[0][0][2]+STACK[1][0][2]],
            [[],[(1,2,7/12,7/6,7/4,.875)],[]],
        ]
        for y,row in enumerate(expected):
            for x,samples in enumerate(row):
                for k,n in enumerate(NAMES):
                    got=f.channels()[n].pixels[y,x]
                    if not samples: assert got is None
                    else: np.testing.assert_allclose(got,[v[k] for v in samples],atol=2e-6,rtol=0)
    print('SDK decoded one-pass deep stack and two independent holdouts; all sample values and closed-form RGBA expectations passed')

# A mixture of unsorted and coincident original samples, boundary points,
# finite/tiny/empty/opaque density, signed associated HDR and alpha-zero
# volumetric radiance. A separate real A/Z matte is the second part.
SUBSET=[
    [[(0,4,3,-1.5,2,.75)],
     [(1,1,-4,6,0,0),(3,3,0,1,0,1),(2,2,0,0,3,.25),(0,0,1,0,0,.5)],
     [(0,4,8,-4,2,0)],[(0,4,3,1,-2,1)]],
    [[(2,2,3,0,0,1),(2,2,0,6,0,1),(4,4,1,1,1,.5)],
     [(0,4,-3,2,4,1e-20)],[],[(0,1,9,2,-1,.5)]],
]
SUBSET_MATTE=[[[ (0,4,0,0,0,.75)],[],[(2,2,0,0,0,.5)],[]],
              [[],[(3,3,0,0,0,1)],[],[]]]
def make_subset(base):
    parts=[]
    for grid,matte,label in [(SUBSET,False,'volume layers'),(SUBSET_MATTE,True,'alpha matte')]:
        p=make_part(grid,exr.ZIPS_COMPRESSION,names=['A','Z','ZBack'] if matte else None,part_name=label)
        hdr=dict(p.header);hdr['type']=exr.deeptile
        td=exr.TileDescription();td.xSize,td.ySize=(3,1) if matte else (2,2);hdr['tiles']=td
        hdr['timeCode']=shot_time()
        if not matte:hdr['chromaticities']=CHROMA
        parts.append(exr.Part(hdr,{k:v.pixels for k,v in p.channels.items()},label))
    exr.File(parts).write(str(base/'subset.exr'))
def verify_subset(base):
    # A spatial crop/pad without depth processing is an exact selected-sample
    # copy in absolute coordinates. HALF -> FLOAT conversions retain all bits
    # of the original representable values.
    out=[
        [[],SUBSET[0][0],SUBSET[0][1],SUBSET[0][2]],
        [[],SUBSET[1][0],SUBSET[1][1],SUBSET[1][2]],
        [[],[],[],[]],
    ]
    clip=[
        [[(1,3,2,-1,4/3,.5)],[(1,1,-4,6,0,0),(2,2,0,0,3,.25)],
         [(1,3,4,-2,1,0)],[(1,3,3,1,-2,1)]],
        [[(2,2,3,0,0,1),(2,2,0,6,0,1)],[(1,3,-1.5,1,2,5e-21)],[],[]],
    ]
    matte=[[[ (1,3,0,0,0,.5)],[],[(2,2,0,0,0,.5)],[]],[[],[],[],[]]]
    for name,expected,origin,names,kind in [
        ('crop',out,(-3,3),NAMES,exr.deeptile),
        ('slab',clip,(-2,3),NAMES,exr.deepscanline),
        ('matte',matte,(-2,3),['A','Z','ZBack'],exr.deeptile),
        ('empty',[[[]]],(100,100),NAMES,exr.deepscanline),
    ]:
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            h=f.header()
            assert h['type']==kind
            assert tuple(h['dataWindow'][0])==origin
            assert tuple(h['dataWindow'][1])==(origin[0]+len(expected[0])-1,origin[1]+len(expected)-1)
            assert tuple(h['displayWindow'][0])==(-4,0)
            assert tuple(h['displayWindow'][1])==(1,5)
            np.testing.assert_array_equal(h['worldToCamera'],np.eye(4))
            np.testing.assert_allclose(h['chromaticities'],CHROMA,atol=1e-7)
            assert (h['timeCode'].hours,h['timeCode'].minutes,h['timeCode'].seconds,h['timeCode'].frame)==(1,2,3,4)
            assert set(f.channels())==set(names)
            for y,row in enumerate(expected):
                for x,pixel in enumerate(row):
                    for n in names:
                        got=f.channels()[n].pixels[y,x]
                        if not pixel: assert got is None
                        else:
                            want=[s[NAMES.index(n)] for s in pixel]
                            # Explicit tolerance for one partial-volume float32
                            # rounding; relative check includes tiny nonzero A.
                            np.testing.assert_allclose(got,want,rtol=1e-6,atol=0)
    print('SDK verified exact original sample order/multiplicity, crop/pad/depth slab, tiny opacity, pure deep matte and empty output')

# Independent ASWF standard xy and linear-algebra calculation (not Kimo's
# managed::conversion), plus ACES published AP0->AP1 reference matrix.
LINEAR_CHROMA={
    'lin_rec709_scene':CHROMA,
    'lin_rec2020_scene':(.708,.292,.170,.797,.131,.046,.3127,.3290),
    'lin_p3d65_scene':(.680,.320,.265,.690,.150,.060,.3127,.3290),
    'lin_ap1_scene':(.713,.293,.165,.830,.128,.044,.32168,.33767),
    'lin_ap0_scene':(.7347,.2653,0.,1.,.0001,-.0770,.32168,.33767),
}
CREATIVE=np.array([[1,.125,0],[-.25,1.5,.25],[0,.5,.75]])
AP0_TO_AP1=np.array([[1.4514393161,-.2365107469,-.2149285693],
                     [-.0765537734,1.1762296998,-.0996759264],
                     [.0083161484,-.0060324498,.9977163014]])
def reference_matrix(source,destination):
    def XYZ(xy):
        x,y=xy
        return np.array([x/y,1.,(1.-x-y)/y])
    def npm_and_white(space):
        c=np.reshape(LINEAR_CHROMA[space],(4,2))
        primaries=np.column_stack([XYZ(v) for v in c[:3]])
        white=XYZ(c[3])
        npm=primaries@np.diag(np.linalg.solve(primaries,white))
        return npm,white
    frm,wf=npm_and_white(source); dst,wt=npm_and_white(destination)
    b=np.array([[.8951,.2664,-.1614],[-.7502,1.7135,.0367],[.0389,-.0685,1.0296]])
    cat=np.linalg.solve(b,np.diag((b@wt)/(b@wf))@b)
    return np.linalg.solve(dst,cat@frm)
def make_color(base):
    for gamut,filename,alias in [
        ('lin_rec709_scene','color_deep.exr','Linear Rec.709 (sRGB)'),
        ('lin_ap0_scene','color_ap0.exr','ACES2065-1'),
    ]:
        p=make_part(SUBSET,exr.ZIPS_COMPRESSION)
        hdr=dict(p.header);hdr['type']=exr.deeptile
        td=exr.TileDescription();td.xSize,td.ySize=3,2;hdr['tiles']=td
        hdr['colorInteropID']=gamut
        hdr['chromaticities']=LINEAR_CHROMA[gamut]
        hdr['ocioColorSpace']=alias
        hdr['oiio:ColorSpace']=gamut
        hdr['whiteLuminance']=100.
        hdr['adoptedNeutral']=np.array(LINEAR_CHROMA[gamut][6:],dtype=np.float32)
        hdr['timeCode']=shot_time()
        if gamut=='lin_ap0_scene':
            # The flag asserts AP0 only; our output does not inherit a
            # container compliance claim merely by selecting AP0 samples.
            hdr['acesImageContainerFlag']=1
        exr.File([exr.Part(hdr,{k:v.pixels for k,v in p.channels.items()})]).write(str(base/filename))
def verify_color(base):
    # Reference matrix calculation uses NumPy's independent linear solver.
    m709=reference_matrix('lin_rec709_scene','lin_ap1_scene')
    np.testing.assert_allclose(reference_matrix('lin_ap0_scene','lin_ap1_scene'),AP0_TO_AP1,atol=1e-10)
    for filename,src,dst,matrix,kind in [
        ('acescg','lin_rec709_scene','lin_ap1_scene',m709,exr.deeptile),
        ('creative','lin_rec709_scene','lin_ap1_scene',2.*CREATIVE@m709,exr.deepscanline),
        ('rec2020','lin_rec709_scene','lin_rec2020_scene',reference_matrix('lin_rec709_scene','lin_rec2020_scene'),exr.deepscanline),
        ('ap0_ap1','lin_ap0_scene','lin_ap1_scene',AP0_TO_AP1,exr.deeptile),
        ('identity','lin_rec709_scene','lin_rec709_scene',np.eye(3),exr.deepscanline),
    ]:
        with exr.File(str(base/(filename+'.exr')),separate_channels=True) as f:
            h=f.header()
            assert h['type']==kind
            assert h['colorInteropID']==dst
            np.testing.assert_allclose(h['chromaticities'],LINEAR_CHROMA[dst],atol=1e-7)
            np.testing.assert_allclose(h['adoptedNeutral'],LINEAR_CHROMA[dst][6:],atol=1e-7)
            assert h['whiteLuminance']==100.
            assert 'ocioColorSpace' not in h and 'oiio:ColorSpace' not in h
            assert 'acesImageContainerFlag' not in h
            assert (h['timeCode'].hours,h['timeCode'].minutes,h['timeCode'].seconds,h['timeCode'].frame)==(1,2,3,4)
            assert tuple(h['dataWindow'][0])==(-2,3)
            assert tuple(h['displayWindow'][0])==(-4,0)
            np.testing.assert_array_equal(h['worldToCamera'],np.eye(4))
            for y,row in enumerate(SUBSET):
                for x,ss in enumerate(row):
                    c=f.channels()
                    if not ss:
                        assert all(c[n].pixels[y,x] is None for n in NAMES)
                        continue
                    expected=np.array(ss)
                    rgb=(matrix@expected[:,2:5].T).T
                    for i,n in enumerate('RGB'):
                        np.testing.assert_allclose(c[n].pixels[y,x],rgb[:,i],atol=1e-6,rtol=1e-6)
                    # Alpha, Z, ZBack are bit-identical originals, including
                    # tiny A and original unsorted/coincident sample lists.
                    for k,n in [(0,'Z'),(1,'ZBack'),(5,'A')]:
                        np.testing.assert_array_equal(c[n].pixels[y,x],expected[:,k].astype(np.float32))
    # The matrix may be applied before flattening or to associated flattened
    # radiance. All original overlapping and additive samples commute, to
    # one rounding in each stored sample; alpha must not change.
    with exr.File(str(base/'flat_src.exr'),separate_channels=True) as a, exr.File(str(base/'flat_dst.exr'),separate_channels=True) as b:
        ar=np.stack([a.channels()[n].pixels for n in 'RGB'],-1)
        br=np.stack([b.channels()[n].pixels for n in 'RGB'],-1)
        np.testing.assert_allclose(br,ar@(2.*CREATIVE@m709).T,atol=3e-6,rtol=1e-6)
        np.testing.assert_array_equal(a.channels()['A'].pixels,b.channels()['A'].pixels)
    print('SDK decoded all deep RGB/Z/A samples and canonical tags; independent Bradford and published ACES matrix and flat commutation passed')

# Native utility channels are bit patterns, not floating color semantics.
# Include true high UINT IDs, distinct quiet/signaling NaN payloads, infinities,
# signed zero, subnormal HALF and intentionally unsorted sample positions.
RAW_COUNTS=[[3,0,2,1,4],[0,2,0,3,1],[1,0,2,0,1]]
LONG_CHANNEL="utility.long.name.for.exact.deep.sample.extraction"
LONG_ATTR="studio.sample.dictionary.long.attribute"
RAW_BITS={
    "object.ID":(np.uint32,np.uint32,[0xffffffff,0xdeadbeef,0x01000001,0]),
    "motion.velocity.X":(np.uint32,np.float32,[0x7fc01234,0x80000000,0x7f800000,0xff800000,0x3f800000]),
    "normal.Sample.Half":(np.uint16,np.float16,[0x7e11,0x8000,0x7c00,0xfc00,0x3c00,0x0001]),
    LONG_CHANNEL:(np.uint32,np.float32,[0x7fa12345,0xffc01234,0x00000001,0x80000000,0x40000000]),
    "P.X":(np.uint32,np.float32,[0x40800000,0x3f800000,0xc0000000]),
}
RAW_SELECT=["object.ID","normal.Sample.Half","motion.velocity.X",LONG_CHANNEL]
def raw_arrays():
    channels={}
    for i,(name,(word,dtype,pattern)) in enumerate(RAW_BITS.items()):
        pixels=np.empty((3,5),dtype=object)
        for y,row in enumerate(RAW_COUNTS):
            for x,n in enumerate(row):
                pixels[y,x]=(np.array([pattern[(y*5+x+j+i)%len(pattern)] for j in range(n)],dtype=word).view(dtype) if n else None)
        channels[name]=pixels
    return channels
def make_raw(base):
    arrays=raw_arrays()
    parts=[]
    for i,(codec,tile) in enumerate([(exr.ZIPS_COMPRESSION,(3,2)),(exr.RLE_COMPRESSION,None),(exr.NO_COMPRESSION,(2,3))]):
        hdr={'type':exr.deeptile if tile else exr.deepscanline,'compression':codec,
             'dataWindow':(np.array([-2,3],np.int32),np.array([2,5],np.int32)),
             'displayWindow':(np.array([-4,0],np.int32),np.array([10,8],np.int32)),
             'worldToCamera':np.eye(4,dtype=np.float32),
             'worldToNDC':np.diag([2,2,1,1]).astype(np.float32),
             'timeCode':shot_time(),'colorInteropID':'data',
             LONG_ATTR:'native object hash and utility sample dictionary',
             'studio.sampleScale':2.5}
        if tile:
            td=exr.TileDescription();td.xSize,td.ySize=tile;hdr['tiles']=td
        chans={n:exr.Channel(n,a,1,1,n in ('object.ID',LONG_CHANNEL)) for n,a in arrays.items()}
        parts.append(exr.Part(hdr,chans,'raw utility '+str(i)))
    exr.File(parts).write(str(base/'raw_channels.exr'))
def verify_raw(source,base):
    arrays=raw_arrays()
    # Independently verify source files really hold every chosen bit pattern
    # under each codec and that SDK doesn't canonicalize NaN while loading.
    def check_channels(chans,origin,w,h,names,expected):
        assert set(chans)==set(names)
        for n in names:
            word,dtype,_=RAW_BITS[n];c=chans[n]
            assert c.pLinear==(n in ('object.ID',LONG_CHANNEL))
            for y in range(h):
                for x in range(w):
                    sx=origin[0]+x+2;sy=origin[1]+y-3
                    want=expected[n][sy,sx] if 0<=sx<5 and 0<=sy<3 else None
                    got=c.pixels[y,x]
                    if want is None: assert got is None
                    else:
                        assert got.dtype==dtype
                        np.testing.assert_array_equal(got.view(word),want.view(word))
    with exr.File(str(source),separate_channels=True) as f:
        for p in f.parts:
            check_channels(p.channels,(-2,3),5,3,RAW_BITS,arrays)
    # Full all-channel output (raw data tag retained), selected scanline crop,
    # real selected tiles with explicitly retained original data tag, empty pad.
    for name,origin,w,h,names,kind,tag,custom in [
        ('all',(-2,3),5,3,RAW_BITS,exr.deepscanline,True,True),
        ('crop',(-3,4),5,3,RAW_SELECT,exr.deepscanline,False,True),
        ('tiled',(-3,4),5,3,RAW_SELECT,exr.deeptile,True,True),
        ('empty',(100,100),1,1,['object.ID'],exr.deeptile,False,False),
    ]:
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            hdr=f.header()
            assert hdr['type']==kind
            assert tuple(hdr['dataWindow'][0])==origin
            assert tuple(hdr['dataWindow'][1])==(origin[0]+w-1,origin[1]+h-1)
            assert tuple(hdr['displayWindow'][0])==(-4,0)
            assert tuple(hdr['displayWindow'][1])==(10,8)
            assert (hdr['timeCode'].hours,hdr['timeCode'].minutes,hdr['timeCode'].seconds,hdr['timeCode'].frame)==(1,2,3,4)
            assert (hdr.get('colorInteropID')=='data')==tag
            assert (LONG_ATTR in hdr)==custom
            if custom: assert hdr[LONG_ATTR]=='native object hash and utility sample dictionary' and hdr['studio.sampleScale']==2.5
            check_channels(f.channels(),origin,w,h,names,arrays)
    print('SDK verified exact native UINT/FLOAT/HALF original bits, nonfinite payloads, sample counts/order, pLinear, long names and custom metadata across scanlines/tiles/empty crop')

# Real independent multipart AOVs sharing native sample keys but NOT sample
# order. Two samples may have identical depths/object ID; UINT sample.ID is
# necessary to disambiguate their own normal/motion/hash data.
JOIN_ANCHORS=['sample.ID','Z','ZBack']
JOIN_PRIMARY=['A','B','G','R','object.ID']
JOIN_SECOND=['motion.X','normal.X']
JOIN_THIRD=['utility.hash']
JOIN_NAMES=JOIN_ANCHORS+JOIN_PRIMARY+JOIN_SECOND+JOIN_THIRD
def join_arrays():
    result={n:np.empty((3,5),dtype=object) for n in JOIN_NAMES}
    for y,row in enumerate(RAW_COUNTS):
        for x,n in enumerate(row):
            for name in JOIN_NAMES:
                if n==0:result[name][y,x]=None;continue
                if name=='sample.ID':
                    ar=np.array([0xf1000000+(y*5+x)*16+j for j in range(n)],dtype=np.uint32)
                elif name=='object.ID':
                    ar=np.array([0xdeadbeef]*n,dtype=np.uint32)
                elif name in ('Z','ZBack'):
                    ar=np.array([4.,4.,2.,8.][:n],dtype=np.float32)
                elif name=='R':
                    ar=np.array([2.,-3.,.25,6.][:n],dtype=np.float32)
                elif name=='G':
                    ar=np.array([-2.,1.,4.,.5][:n],dtype=np.float16)
                elif name=='B':
                    ar=np.array([4.,3.,-2.,.5][:n],dtype=np.float32)
                elif name=='A':
                    ar=np.array([.5,1.,0.,.25][:n],dtype=np.float32)
                elif name=='motion.X':
                    ar=np.array([0x7fc01234,0x80000000,0x7f800000,0x00000001][:n],dtype=np.uint32).view(np.float32)
                elif name=='normal.X':
                    ar=np.array([0x7e11,0x8000,0x3c00,0x0001][:n],dtype=np.uint16).view(np.float16)
                else:
                    ar=np.array([0xffffffff,0x01000001,0xdeadbeef,0x8ff10000][:n],dtype=np.uint32)
                result[name][y,x]=ar
    return result
def make_join(base):
    original=join_arrays()
    parts=[]
    for i in range(11):
        names=JOIN_ANCHORS+(JOIN_PRIMARY if i==0 else JOIN_THIRD if i==2 else JOIN_SECOND)
        hdr={'type':exr.deepscanline if i in (1,4,6) else exr.deeptile,
             'compression':[exr.ZIPS_COMPRESSION,exr.RLE_COMPRESSION,exr.NO_COMPRESSION][i%3],
             'dataWindow':(np.array([-2 if i!=7 else -1,3],np.int32),np.array([2 if i!=7 else 3,5],np.int32)),
             'displayWindow':(np.array([-4,0],np.int32),np.array([10,8],np.int32)),
             'worldToCamera':np.eye(4,dtype=np.float32),'worldToNDC':np.eye(4,dtype=np.float32),
             'timeCode':shot_time(),'colorInteropID':'lin_rec709_scene','chromaticities':CHROMA,
             'studio.sampleDictionary':'common-v1' if i!=8 else 'different-v2'}
        if hdr['type']==exr.deeptile:
            td=exr.TileDescription();td.xSize,td.ySize=3,2;hdr['tiles']=td
        chans={}
        for name in names:
            pixels=np.empty((3,5),dtype=object)
            for y,row in enumerate(RAW_COUNTS):
                for x,n in enumerate(row):
                    old=original[name][y,x]
                    if n==0:pixels[y,x]=None;continue
                    perm=np.arange(n) if i==0 else np.roll(np.arange(n),1) if i==2 else np.arange(n)[::-1]
                    vals=old[perm].copy()
                    if x==0 and y==0:
                        if i==3 and name=='sample.ID':vals[1]=vals[0] # duplicate exact tuple for same-depth pair below
                        if i==3 and name in ('Z','ZBack'):vals[1]=vals[0]
                        if i==4 and name=='sample.ID':vals[0]^=np.uint32(1<<15)
                        if i==5 and name=='Z':vals[0]=np.float32(2.5)
                        if i==6:vals=vals[:-1]
                    if i==9 and name=='sample.ID':vals=vals.view(np.float32)
                    pixels[y,x]=vals
            chans[name]=exr.Channel(name,pixels,1,1,name in ('sample.ID','object.ID','utility.hash') and not (i==10 and name=='sample.ID'))
        parts.append(exr.Part(hdr,chans,'AOV join part '+str(i)))
    exr.File(parts).write(str(base/'join_plates.exr'))
def verify_join(source,base):
    expected=join_arrays()
    # Independently demonstrate reversed and cyclic original sample lists
    # existed in the SDK input, not manufactured as a post-hoc output.
    with exr.File(str(source),separate_channels=True) as f:
        np.testing.assert_array_equal(f.parts[0].channels['sample.ID'].pixels[0,0],expected['sample.ID'][0,0])
        np.testing.assert_array_equal(f.parts[1].channels['sample.ID'].pixels[0,0],expected['sample.ID'][0,0][::-1])
        np.testing.assert_array_equal(f.parts[2].channels['sample.ID'].pixels[0,0],np.roll(expected['sample.ID'][0,0],1))
    for name,typ in [('joined',exr.deepscanline),('tiled',exr.deeptile)]:
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            hdr=f.header();assert hdr['type']==typ
            assert tuple(hdr['dataWindow'][0])==(-2,3) and tuple(hdr['displayWindow'][1])==(10,8)
            assert hdr['colorInteropID']=='lin_rec709_scene'
            assert hdr['studio.sampleDictionary']=='common-v1'
            assert set(f.channels())==set(JOIN_NAMES)
            for n in JOIN_NAMES:
                c=f.channels()[n]
                assert c.pLinear==(n in ('sample.ID','object.ID','utility.hash'))
                for y,row in enumerate(RAW_COUNTS):
                    for x,count in enumerate(row):
                        a=c.pixels[y,x];b=expected[n][y,x]
                        if count==0:assert a is None
                        else:
                            assert a.dtype==b.dtype
                            word=np.uint16 if b.dtype==np.float16 else np.uint32
                            np.testing.assert_array_equal(a.view(word),b.view(word))
    print('SDK proved joined genuine reordered deep AOV plates, primary sample order and native bytes including coincident depths, UINT IDs and NaN payloads')

# Density editing must retain raw native IDs and arbitrary nonfinite AOVs.
# Two explicitly associated RGB passes share A; the scalar matte has HALF A.
DENSITY_PASSES=[{'r':'R','g':'G','b':'B'},{'r':'lighting.R','g':'lighting.G','b':'lighting.B'}]
DENSITY_META='studio.sampleDictionary'
def density_arrays(matte=False,grid=None):
    if grid is None: grid=SUBSET if not matte else SUBSET_MATTE
    h,w=len(grid),len(grid[0])
    names=['A','Z','ZBack'] if matte else list(NAMES)+['lighting.R','lighting.G','lighting.B']
    arrays={}
    for n in names:
        key=n.split('.')[-1]
        index=NAMES.index(key);dtype=np.float16 if key=='G' or (matte and key=='A') else np.float32
        p=np.empty((h,w),dtype=object)
        for y,row in enumerate(grid):
            for x,samples in enumerate(row):
                p[y,x]=np.array([s[index]*(2 if n.startswith('lighting.') else 1) for s in samples],dtype=dtype) if samples else None
        arrays[n]=p
    for name,dtype,pattern in [
        ('sample.ID',np.uint32,[0xffffffff,0x01000001,0xdeadbeef,0x01000002]),
        ('utility.nan',np.float32,[0x7fc01234,0x80000000,0x7f800000,0x00000001]),
        ('utility.half',np.float16,[0x7e11,0x8000,0x7c00,0x0001]),
    ]:
        p=np.empty((h,w),dtype=object)
        for y,row in enumerate(grid):
            for x,samples in enumerate(row):
                word=np.uint16 if dtype==np.float16 else np.uint32
                p[y,x]=np.array([pattern[(x+y+j)%4] for j in range(len(samples))],dtype=word).view(dtype) if samples else None
        arrays[name]=p
    return arrays
def make_density(base):
    parts=[]
    for matte in [False,True]:
        label='native matte' if matte else 'two associated passes'
        h,w=2,4;hdr={'type':exr.deepscanline if matte else exr.deeptile,
            'compression':exr.RLE_COMPRESSION if matte else exr.ZIPS_COMPRESSION,
            'dataWindow':(np.array([-2,3],np.int32),np.array([1,4],np.int32)),
            'displayWindow':(np.array([-4,0],np.int32),np.array([1,5],np.int32)),
            'worldToCamera':np.eye(4,dtype=np.float32),'timeCode':shot_time(),
            'colorInteropID':'data' if matte else 'lin_rec709_scene',
            DENSITY_META:'original depth and sample IDs unchanged'}
        if not matte:
            td=exr.TileDescription();td.xSize,td.ySize=3,2;hdr['tiles']=td;hdr['chromaticities']=CHROMA
        parts.append(exr.Part(hdr,{n:exr.Channel(n,p,1,1,n=='sample.ID') for n,p in density_arrays(matte).items()},label))
    exr.File(parts).write(str(base/'density.exr'))
def verify_density(source,base):
    # Decode the source independently (including exact utility payload bits).
    with exr.File(str(source),separate_channels=True) as f:
        original=[{k:c.pixels for k,c in p.channels.items()} for p in f.parts]
    for name,matte,d,all_samples,kind in [
        ('volume',False,.5,False,exr.deepscanline),
        ('zero',False,0.,True,exr.deeptile),
        ('identity',False,1.,False,exr.deepscanline),
        ('matte',True,2.,True,exr.deeptile),
    ]:
        source_arrays=original[int(matte)]
        edited=['A'] if matte else ['A','R','G','B','lighting.R','lighting.G','lighting.B']
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            hdr=f.header()
            assert hdr['type']==kind
            assert tuple(hdr['dataWindow'][0])==(-2,3) and tuple(hdr['displayWindow'][1])==(1,5)
            assert hdr[DENSITY_META]=='original depth and sample IDs unchanged'
            assert hdr['colorInteropID']==('data' if matte else 'lin_rec709_scene')
            assert set(f.channels())==set(source_arrays)
            for n,ar in source_arrays.items():
                ch=f.channels()[n]
                assert ch.pLinear==(n=='sample.ID')
                for y in range(2):
                    for x in range(4):
                        src=ar[y,x];got=ch.pixels[y,x]
                        if src is None:assert got is None;continue
                        if n not in edited or d==1.:
                            assert got.dtype==src.dtype
                            word=np.uint16 if src.dtype==np.float16 else np.uint32
                            np.testing.assert_array_equal(got.view(word),src.view(word))
                        else:
                            assert got.dtype==np.float32
                            alpha=source_arrays['A'][y,x].astype(np.float64)
                            z=source_arrays['Z'][y,x];back=source_arrays['ZBack'][y,x]
                            expected=[]
                            for j,a in enumerate(alpha):
                                apply=all_samples or back[j]>z[j]
                                if not apply:new_a=a;gain=1.
                                elif d==0.:new_a=0.;gain=0.
                                elif a==0.:new_a=0.;gain=d
                                elif a==1.:new_a=1.;gain=1.
                                else:new_a=-np.expm1(d*np.log1p(-a));gain=new_a/a
                                expected.append(new_a if n=='A' else float(src[j])*gain)
                            # Independent density formula and exact original
                            # α-zero emission, including tiny finite opacity.
                            np.testing.assert_allclose(got,np.array(expected,np.float32),atol=0,rtol=1e-6)
    print('SDK verified both associated RGB passes, exact native depth and ID/AOV bits, volume/point density scope, opaque/tiny/zero emission and pure matte output')

# Deliberately registered offset holdout, not same-index matching. Original
# samples include unsorted overlapping volumes, tied opaque points/volumes,
# an alpha-zero emissive interval, signed/HDR radiance and a valid matte-only
# row outside the primary window. Preserve original native utility bits.
VIS_GRID=[
 [[(2,5,-3,2,5,.875),(1,1,2,-1,5,.25),(0,4,4,-6,1,.75),(1.5,5,2,3,-2,0)],
  [(2,2,3,0,0,1),(2,2,0,6,0,1),(2,2,0,0,8,.5),(4,4,2,3,1,0)],
  [(1,4,3,-1,1,1),(1,1,2,1,1,.5),(1,3,-3,4,2,.75)],
  [(2,2,1,-2,3,1e-20),(2,2,-1,4,5,0)]],
 [[(2,2,5,1,-1,.5)],[],[(1,1,1,2,3,1),(3,3,4,5,6,0)],[(0,2,1,2,3,.875)]]
]
VIS_HOLD=[
 [[(0,0,0,0,0,.5)],[],[],[]],
 [[],[(1.25,4.5,0,0,0,.625)],[(2,2,0,0,0,1)],[(1,2,0,0,0,1)]],
 [[],[(1,1,0,0,0,.75)],[],[(3,3,0,0,0,.5)]],
 [[(1,2,0,0,0,.25)],[],[],[]],
]
def make_visibility(base):
    src=make_part(VIS_GRID,exr.ZIPS_COMPRESSION,origin=(-2,3),part_name='visibility primary')
    hdr=dict(src.header);hdr['type']=exr.deeptile;td=exr.TileDescription();td.xSize,td.ySize=3,2;hdr['tiles']=td
    hdr[DENSITY_META]='visibility originals unchanged';hdr['timeCode']=shot_time();hdr['chromaticities']=CHROMA
    source=exr.Part(hdr,{n:exr.Channel(n,p,1,1,n=='sample.ID') for n,p in density_arrays(False,VIS_GRID).items()},'visibility primary')
    matte=make_part(VIS_HOLD,exr.RLE_COMPRESSION,origin=(-3,2),names=['A','Z','ZBack'],part_name='shifted extinction')
    hm=dict(matte.header);hm['timeCode']=shot_time()
    hold=exr.Part(hm,{n:c.pixels for n,c in matte.channels.items()},'shifted extinction')
    exr.File([source,hold]).write(str(base/'visibility.exr'))

def reference_visibility(src,hold):
    """Independent direct integral per original source, not a merged-bin sweep.
    Integrate each volume's source density against total transmittance from
    the raw sample list, via 48-point Gauss-Legendre per smooth interval.
    Handle exact opaque point/start limits separately; no engine functions."""
    if not src:return np.array([],dtype=np.float64)
    import math
    plates=src+hold
    def tau(a):return -math.log1p(-a)
    def T(z,include_points=False):
        total=0.
        for f,b,a in plates:
            if b>f:fraction=min(max((z-f)/(b-f),0.),1.)
            else:fraction=float(f<z or (include_points and f==z))
            if fraction==0. or a==0.:continue
            if a==1.:return 0.
            total+=tau(a)*fraction
        return math.exp(-total)
    nodes,weights=np.polynomial.legendre.leggauss(48)
    want=[]
    for z,b,a in src:
        if b<=z:
            coinc=[aa for f,bb,aa in plates if bb<=f and f==z]
            opaque=coinc.count(1.)
            if opaque:w=T(z)/opaque if a==1. else 0.
            else:
                total=sum(tau(x) for x in coinc)
                mix=1. if total==0. else -math.expm1(-total)/total
                w=T(z)*mix*(1. if a==0. else tau(a)/a)
        elif a==1.:
            # Exactly opaque homogeneous interval emits at its front limit;
            # coincident points precede it and same-start opaque intervals tie.
            num=sum(aa==1. and f==z and bb>f for f,bb,aa in plates)
            w=T(z,True)/num
        else:
            endpoints=sorted({z,b}|{v for f,bb,_ in plates for v in (f,bb) if z<v<b})
            integral=0.
            for f,g in zip(endpoints,endpoints[1:]):
                mid=(g+f)/2.;half=(g-f)/2.
                integral+=half*sum(float(w)*T(mid+half*float(n)) for n,w in zip(nodes,weights))
            w=integral*(1. if a==0. else tau(a)/a)/(b-z)
        want.append(w)
    return np.array(want,dtype=np.float64)

def verify_visibility(source,base):
    with exr.File(str(source),separate_channels=True) as f:
        source_parts=[{n:c.pixels for n,c in p.channels.items()} for p in f.parts]
        headers=[p.header for p in f.parts]
        original=source_parts[0]
        assert tuple(headers[0]['dataWindow'][0])==(-2,3)
        assert tuple(headers[1]['dataWindow'][0])==(-3,2)
        for filename,use_hold,kind in [('self',False,exr.deepscanline),('held',True,exr.deeptile)]:
            with exr.File(str(base/(filename+'.exr')),separate_channels=True) as out:
                channels=out.channels();hdr=out.header()
                assert hdr['type']==kind and tuple(hdr['dataWindow'][0])==(-2,3)
                assert tuple(hdr['displayWindow'][1])==(1,5)
                assert hdr[DENSITY_META]=='visibility originals unchanged'
                assert set(channels)==set(original)|{'vis.weight','vis.alpha'}
                for name,c in channels.items():
                    assert c.pLinear==(name in ('sample.ID','vis.weight','vis.alpha'))
                for y,row in enumerate(VIS_GRID):
                    for x,pixel in enumerate(row):
                        for n,p in original.items():
                            a=p[y,x];b=channels[n].pixels[y,x]
                            if a is None:assert b is None
                            else:
                                assert a.dtype==b.dtype
                                word=np.uint16 if a.dtype==np.float16 else np.uint32
                                np.testing.assert_array_equal(a.view(word),b.view(word))
                        weight=channels['vis.weight'].pixels[y,x];alpha=channels['vis.alpha'].pixels[y,x]
                        if not pixel:assert weight is None and alpha is None;continue
                        p=[(float(s[0]),float(s[1]),float(s[-1])) for s in pixel]
                        hx=x+1;hy=y+1
                        h=[] if not use_hold or hx>=len(VIS_HOLD[0]) else [(float(s[0]),float(s[1]),float(s[-1])) for s in VIS_HOLD[hy][hx]]
                        # Match native source f32 alpha exactly, including the
                        # tiny alpha sample whose decimal spelling is rounded.
                        p=[(z,b,float(np.float32(a))) for z,b,a in p]
                        expected=reference_visibility(p,h)
                        assert weight.dtype==alpha.dtype==np.float32
                        np.testing.assert_allclose(weight,expected.astype(np.float32),rtol=2e-6,atol=1e-7)
                        np.testing.assert_allclose(alpha,(expected*np.array([s[2] for s in p])).astype(np.float32),rtol=2e-6,atol=1e-27)
    print('SDK verified exact original native bits, true registered shifted matte, opaque tie limits, and per-sample optical weights against independent depth quadrature')

# Genuine object labels, including repeated UINT identities and opaque FLOAT
# words which deliberately encode signed-zero and distinct NaN/Inf patterns.
# They are renderer-provided labels for this fixture, not numerical floats.
ID_UINT=[0xffffffff,0x01000001,0xffffffff,0xdeadbeef,0x00000000]
ID_FLOAT=[0x7fc01234,0x80000000,0x00000000,0x7fc05678,0x7f800000]
ID_UINT_GROUPS={"A":[0xffffffff,0x01000001,0xdeadbeef,0],"hero.mask":[0xffffffff],"props.mask":[0x01000001],"joined.mask":[0xffffffff,0x01000001],"absent.mask":[0x12345678]}
ID_FLOAT_GROUPS={"A":ID_FLOAT,"negativeZero.mask":[0x80000000],"positiveZero.mask":[0x00000000],"nanFirst.mask":[0x7fc01234],"nanSecond.mask":[0x7fc05678],"inf.mask":[0x7f800000]}
def make_id_mattes(base):
    with exr.File(str(base/'visibility.exr'),separate_channels=True) as old:
        parts=[]
        for i,p in enumerate(old.parts):
            channels={n:exr.Channel(n,c.pixels,1,1,c.pLinear) for n,c in p.channels.items()}
            if i==0:
                for name,pattern,dtype in [('object.ID',ID_UINT,np.uint32),('object.floatBits',ID_FLOAT,np.float32)]:
                    values=np.empty((2,4),dtype=object)
                    for y,row in enumerate(VIS_GRID):
                        for x,pixel in enumerate(row):
                            values[y,x]=np.array([pattern[(x+2*y+j)%len(pattern)] for j in range(len(pixel))],dtype=np.uint32).view(dtype) if pixel else None
                    channels[name]=exr.Channel(name,values,1,1,True)
            parts.append(exr.Part(dict(p.header),channels,'native ID primary' if i==0 else 'shifted ID extinction'))
        exr.File(parts).write(str(base/'id_mattes.exr'))

def verify_id_mattes(source,base):
    import json
    with exr.File(str(source),separate_channels=True) as original:
        for filename,domain,id_name,groups,use_hold in [('uint','uint32','object.ID',ID_UINT_GROUPS,False),('uint_held','uint32','object.ID',ID_UINT_GROUPS,True),('float_held','float32_bits','object.floatBits',ID_FLOAT_GROUPS,True)]:
            expect={n:np.zeros((2,4),np.float64) for n in groups}
            id_pixels=original.parts[0].channels[id_name].pixels
            for y,row in enumerate(VIS_GRID):
                for x,pixel in enumerate(row):
                    if not pixel:continue
                    p=[(float(s[0]),float(s[1]),float(np.float32(s[-1]))) for s in pixel]
                    h=[] if not use_hold or x+1>=len(VIS_HOLD[0]) else [(float(s[0]),float(s[1]),float(np.float32(s[-1]))) for s in VIS_HOLD[y+1][x+1]]
                    contribution=reference_visibility(p,h)*np.array([s[2] for s in p])
                    ids=id_pixels[y,x].view(np.uint32)
                    pattern=ID_UINT if domain=='uint32' else ID_FLOAT
                    np.testing.assert_array_equal(ids,np.array([pattern[(x+2*y+j)%len(pattern)] for j in range(len(pixel))],dtype=np.uint32))
                    for n,members in groups.items():expect[n][y,x]=sum(c for c,u in zip(contribution,ids) if int(u) in members)
            with exr.File(str(base/(filename+'.exr')),separate_channels=True) as out:
                hdr=out.header();channels=out.channels()
                assert hdr['type']==exr.scanlineimage and tuple(hdr['dataWindow'][0])==(-2,3) and tuple(hdr['displayWindow'][1])==(1,5)
                assert hdr['colorInteropID']=='data' and 'chromaticities' not in hdr
                np.testing.assert_array_equal(hdr['worldToCamera'],np.eye(4,dtype=np.float32))
                manifest=json.loads(hdr['kimoDeepIdMatte'])
                assert manifest['id_domain']==domain and manifest['id_channel']==id_name
                assert {g['channel']:{int(i,16) for i in g['ids']} for g in manifest['groups']}=={n:set(v) for n,v in groups.items()}
                assert set(channels)==set(groups)
                for n,c in channels.items():
                    assert c.pLinear and c.pixels.dtype==np.float32
                    np.testing.assert_allclose(c.pixels,expect[n].astype(np.float32),rtol=2e-6,atol=1e-27)
                if domain=='uint32':
                    np.testing.assert_allclose(channels['joined.mask'].pixels,channels['hero.mask'].pixels+channels['props.mask'].pixels,rtol=2e-6,atol=1e-27)
                    assert np.all(channels['absent.mask'].pixels==0)
                else:
                    # Equal numeric zero values are distinct raw labels; the
                    # fixture contains separate visible -0 and +0 identities.
                    assert not np.array_equal(channels['negativeZero.mask'].pixels,channels['positiveZero.mask'].pixels)
                    assert expect['nanSecond.mask'][0,3]>0. # tiny alpha, not NaN sanitization
    print('SDK verified real flat named FLOAT ID mattes, exact UINT and FLOAT-word membership and independently integrated sums including shifted holdout, distinct signed zeros and NaN payloads')

# Five original plates with genuinely offset data windows, mixed codecs and
# explicit alternate pass names on one beauty and one holdout. The top-left
# original pixel has three opaque beauty points and a concurrent opaque
# holdout; overscan includes emission-only, extinction-only and empty pixels.
CONTRIB_GRIDS=[STACK[0],STACK[1],
    [[[(1,3,8,-2,4,0)],[],[],[]],[[],*STACK[2][0]],[[],*STACK[2][1]]],
    STACK[3],
    [[[],[(1,1,0,0,0,.5)],[],[]],
     [[],[(4,4,0,0,0,1)],[(4,4,0,0,0,.25)],[(3.5,3.5,0,0,0,.25)]],
     [[],[],[(1.5,2.5,0,0,0,.5)],[]]],
]
CONTRIB_ORIGINS=[(-2,3),(-2,3),(-3,2),(-2,3),(-3,2)]
CONTRIB_LABELS=['character','fill','emission','foreground','set']
def make_contributions(base):
    parts=[]
    for i,(grid,origin) in enumerate(zip(CONTRIB_GRIDS,CONTRIB_ORIGINS)):
        p=make_part(grid,[exr.ZIPS_COMPRESSION,exr.NO_COMPRESSION,exr.RLE_COMPRESSION,exr.ZIPS_COMPRESSION,exr.NO_COMPRESSION][i],origin,names=['A','Z','ZBack'] if i>=3 else None,part_name=CONTRIB_LABELS[i])
        hdr=dict(p.header);hdr['timeCode']=shot_time()
        if i<3:hdr['chromaticities']=CHROMA
        if i in (0,2,3):
            td=exr.TileDescription();td.xSize,td.ySize=(2,1) if i==0 else (3,2);hdr['type']=exr.deeptile;hdr['tiles']=td
        ch={('comp.'+k if i==1 and k in 'RGBA' else ('matte.A' if i==4 and k=='A' else k)):v.pixels for k,v in p.channels.items()}
        parts.append(exr.Part(hdr,ch,CONTRIB_LABELS[i]))
    exr.File(parts).write(str(base/'contribution_stack.exr'))

def verify_contributions(source,base):
    import json
    # SDK confirms the selected parts truly have offset raster windows and
    # alternate pass names, rather than manufacturing an output expectation.
    with exr.File(str(source),separate_channels=True) as f:
        for i,(x,y) in enumerate(CONTRIB_ORIGINS):
            assert tuple(f.parts[i].header['dataWindow'][0])==(x,y)
        assert 'comp.R' in f.parts[1].channels and 'matte.A' in f.parts[4].channels
    for file,total in [('breakdown',True),('passes_only',False)]:
        expected={'ray.T':np.ones((3,4),np.float64)}
        for i,name in enumerate(CONTRIB_LABELS):
            for c in 'RGBA' if i<3 else 'A':expected[name+'.'+c]=np.zeros((3,4),np.float64)
        if total:
            for c in 'RGBA':expected[c]=np.zeros((3,4),np.float64)
        for y in range(3):
            for x in range(4):
                ax,ay=x-3,y+2
                layers=[]
                for grid,(ox,oy) in zip(CONTRIB_GRIDS,CONTRIB_ORIGINS):
                    j,k=ax-ox,ay-oy
                    layers.append(grid[k][j] if 0<=k<len(grid) and 0<=j<len(grid[0]) else [])
                specs=[[(float(s[0]),float(s[1]),float(np.float32(s[-1]))) for s in layer] for layer in layers]
                expected['ray.T'][y,x]=np.prod([1-a for layer in specs for _,_,a in layer],dtype=np.float64)
                for i,label in enumerate(CONTRIB_LABELS):
                    # Independent direct quadrature of each plate's original
                    # samples against ALL other extinction; no intermediate
                    # deep merge or production contribution sweep.
                    w=reference_visibility(specs[i],[s for j,p in enumerate(specs) if j!=i for s in p])
                    for slot,c in enumerate('RGBA'):
                        if i>=3 and c!='A':continue
                        v=sum(float(wj)*float(s[slot+2]) for wj,s in zip(w,layers[i]))
                        expected[label+'.'+c][y,x]=v
                        if i<3 and total:expected[c][y,x]+=v
        with exr.File(str(base/(file+'.exr')),separate_channels=True) as f:
            hdr=f.header();channels=f.channels()
            assert hdr['type']==exr.scanlineimage and tuple(hdr['dataWindow'][0])==(-3,2) and tuple(hdr['dataWindow'][1])==(0,4)
            assert tuple(hdr['displayWindow'][0])==(-4,0) and tuple(hdr['displayWindow'][1])==(1,5)
            assert hdr['colorInteropID']=='lin_rec709_scene'
            np.testing.assert_allclose(hdr['chromaticities'],CHROMA,atol=1e-7)
            manifest=json.loads(hdr['kimoDeepStackContributions'])
            assert manifest['include_total_beauty_rgba']==total and [l['label'] for l in manifest['layers']]==CONTRIB_LABELS
            assert set(channels)==set(expected)
            for n,c in channels.items():
                assert c.pixels.dtype==np.float32 and c.pLinear==(n=='ray.T' or n=='A' or n.endswith('.A'))
                np.testing.assert_allclose(c.pixels,expected[n].astype(np.float32),rtol=2e-6,atol=2e-6)
            alpha_sum=sum(channels[label+'.A'].pixels for label in CONTRIB_LABELS)
            np.testing.assert_allclose(alpha_sum+channels['ray.T'].pixels,1.,rtol=0,atol=2e-6)
            if total:
                for c in 'RGBA':np.testing.assert_allclose(channels[c].pixels,sum(channels[label+'.'+c].pixels for label in CONTRIB_LABELS[:3]),rtol=2e-6,atol=2e-6)
    print('SDK verified genuine named per-original-plate RGB/coverage and holdout absorption against independent depth quadrature, union registration, and conserved optical transmittance')

# An irreducible signed-HDR cancellation residual. The original ray emits
# +max, +1, -max at distinct depths with no extinction. Each stored plate
# subtotal rounds to ±max, yet the native one-pass beauty must retain +1.
def make_contribution_cancel(base):
    m=float(np.finfo(np.float32).max)
    a=make_part([[[(1,1,m,0,0,0),(2,2,1,0,0,0)]]],exr.ZIPS_COMPRESSION,part_name='positive emission')
    b=make_part([[[(3,3,-m,0,0,0)]]],exr.NO_COMPRESSION,part_name='negative emission')
    exr.File([a,b]).write(str(base/'contribution_cancel.exr'))

# Actual named, conflicting and ambiguous OCIO/OIIO metadata declarations.
# This does not alter legacy optical flatten's caller-declared color contract.
def make_contribution_color_contract(base):
    tags=[('custom explicit linear',{'colorInteropID':'lin_mystudio_scene','ocioColorSpace':'lin_mystudio_scene'}),
          ('known nonlinear alias',{'ocioColorSpace':'sRGB'}),
          ('contradictory alias',{'colorInteropID':'lin_rec709_scene','oiio:ColorSpace':'ACEScg'}),
          ('known matching alias',{'colorInteropID':'lin_rec709_scene','ocioColorSpace':'Linear Rec.709'}),
          ('ambiguous config alias',{'ocioColorSpace':'Linear'}),
          ('untagged caller contract',{})]
    parts=[]
    for label,meta in tags:
        p=make_part([[[(1,1,1,2,3,.5)]]],exr.NO_COMPRESSION,part_name=label)
        hdr=dict(p.header);hdr.pop('colorInteropID',None);hdr.update(meta)
        parts.append(exr.Part(hdr,{n:c.pixels for n,c in p.channels.items()},label))
    exr.File(parts).write(str(base/'contribution_color_contract.exr'))

def verify_contribution_cancel(source,base):
    import math
    with exr.File(str(source),separate_channels=True) as f:
        original=[v for p in f.parts for v in p.channels['R'].pixels[0,0].astype(np.float64)]
        want=math.fsum(original)
        assert want==1. and all(np.all(p.channels['A'].pixels[0,0]==0.) for p in f.parts)
    with exr.File(str(base/'cancel.exr'),separate_channels=True) as f:
        m=np.finfo(np.float32).max;ch=f.channels()
        assert ch['positive.R'].pixels[0,0]==m and ch['negative.R'].pixels[0,0]==-m
        assert float(ch['positive.R'].pixels[0,0])+float(ch['negative.R'].pixels[0,0])==0.
        # Root total is not reconstructed from these rounded layer outputs.
        assert ch['R'].pixels[0,0]==want
        assert all(ch[n].pixels[0,0]==0. for n in ('A','G','B','positive.A','negative.A'))
        assert ch['ray.T'].pixels[0,0]==1.
    print('SDK verified native root total retains exact signed HDR cancellation residual despite separate FLOAT AOV rounding')

# Conventional RGB-named utility components (signed normal vector) without
# their own alpha are not associated radiance. A separate auxiliary beauty
# pass has an independent corresponding alpha. Explicitly acknowledge the
# former instead of muting data or silently leaving actual radiance behind.
def make_id_mask_independent(base):
    with exr.File(str(base/'id_mattes.exr'),separate_channels=True) as f:
        p=f.parts[0];hdr=dict(p.header);hdr.pop('name',None)
        channels={n:exr.Channel(n,c.pixels,1,1,c.pLinear) for n,c in p.channels.items()}
        ids=p.channels['object.ID'].pixels
        specs=[('normal.R',np.float32,-.75,True),('normal.G',np.float16,-0.,True),('normal.B',np.float32,.5,True),('aux.R',np.float32,.125,False),('aux.G',np.float16,.25,False),('aux.B',np.float32,.375,False),('aux.A',np.float32,.25,False)]
        for name,dtype,value,linear in specs:
            a=np.empty(ids.shape,dtype=object)
            for y,row in enumerate(ids):
                for x,pix in enumerate(row):a[y,x]=np.full(len(pix),value,dtype=dtype) if pix is not None else None
            channels[name]=exr.Channel(name,a,1,1,linear)
        exr.File(hdr,channels).write(str(base/'id_mask_independent.exr'))

def verify_id_mask(source,matte_source,base):
    # Independently compare EVERY native word from actual SDK-authored input
    # samples, replacing only requested corresponding optical values by the
    # native all-zero word. FLOAT IDs are categorical raw words, not values.
    import json
    cases=[('keep_uint',source,0,'object.ID','uint32',[0xffffffff],'keep',exr.deeptile),
           ('remove_float',source,0,'object.floatBits','float32_bits',[0x80000000,0x7fc01234],'remove',exr.deepscanline),
           ('absent_remove',source,0,'object.ID','uint32',[0x12345678],'remove',exr.deepscanline),
           ('absent_keep',source,0,'object.ID','uint32',[0x12345678],'keep',exr.deeptile),
           ('holdout_half',matte_source,1,'sample.ID','uint32',[0xdeadbeef],'remove',exr.deeptile),
           ('independent_kept',source.parent/'id_mask_independent.exr',0,'object.ID','uint32',[0xffffffff],'remove',exr.deepscanline)]
    for filename,original,part,id_name,domain,ids,mode,storage in cases:
        semantic={'A'} if filename=='holdout_half' else {'A','R','G','B','lighting.R','lighting.G','lighting.B'}
        with exr.File(str(original),separate_channels=True) as inp,exr.File(str(base/(filename+'.exr')),separate_channels=True) as out:
            p=inp.parts[part];src=p.channels;dst=out.channels();hdr=out.header()
            assert hdr['type']==storage and tuple(hdr['dataWindow'][0])==tuple(p.header['dataWindow'][0]) and tuple(hdr['dataWindow'][1])==tuple(p.header['dataWindow'][1])
            assert set(src)==set(dst) and hdr['studio.sampleDictionary']==p.header['studio.sampleDictionary']
            manifest=json.loads(hdr['kimoDeepIdMask']);assert manifest['source_part_index']==part and manifest['id_domain']==domain and manifest['id_channel']==id_name and manifest['mode']==mode
            assert {int(n,16) for n in manifest['ids']}==set(ids)
            id_pixels=src[id_name].pixels;matches=muted=0
            for y,row in enumerate(id_pixels):
                for x,labels in enumerate(row):
                    if labels is None:
                        assert all(c.pixels[y,x] is None for c in dst.values());continue
                    w=labels.view(np.uint32);hit=np.isin(w,np.array(ids,np.uint32));mute=~hit if mode=='keep' else hit
                    matches+=int(hit.sum());muted+=int(mute.sum())
                    for n,c in src.items():
                        a=c.pixels[y,x];b=dst[n].pixels[y,x]
                        assert a.dtype==b.dtype and c.pLinear==dst[n].pLinear and len(a)==len(b)
                        word=np.uint16 if a.dtype==np.float16 else np.uint32
                        expected=a.view(word).copy()
                        if n in semantic:expected[mute]=0
                        np.testing.assert_array_equal(b.view(word),expected)
            if filename=='holdout_half':assert matches==muted==2 and dst['A'].pixels[0,0].dtype==np.float16
            if filename=='absent_keep':assert matches==0 and muted==17
            if filename=='absent_remove':assert matches==0 and muted==0
    # Kimo's actual optical flatten of the edited samples reveals only
    # ORIGINAL retained ones (the alpha-zero emitter behind a removed opaque
    # point). These are not inferred/reconstructed missing geometry.
    for filename,wants in [('keep_flat',{(0,1):[0,6,0,1],(0,2):[3,-1,1,1],(1,2):[4,5,6,0]}),('keep_lighting_flat',{(1,2):[8,10,12,0]}),('remove_flat',{(0,1):[0,6,0,1]})]:
        with exr.File(str(base/(filename+'.exr')),separate_channels=True) as f:
            a=np.stack([f.channels()[c].pixels for c in 'RGBA'],-1)
            for (y,x),want in wants.items():np.testing.assert_array_equal(a[y,x],want)
    with exr.File(str(base/'absent_keep_flat.exr'),separate_channels=True) as f:
        assert all(np.all(f.channels()[n].pixels==0.) for n in 'RGBA')
    print('SDK verified every original native ID/depth/utility/untouched RGB word and HALF opacity type, exact muted +0, original sample order, and actual optical visibility of previously occluded original samples')

def verify_routed(base):
    verify(base)
    # Verify inherited standard attributes on the actual deep and flat outputs.
    for name in ('merged','flat','held'):
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            np.testing.assert_allclose(f.header()['chromaticities'],CHROMA,atol=1e-7)
            tc=f.header()['timeCode']; assert (tc.hours,tc.minutes,tc.seconds,tc.frame)==(1,2,3,4)
            assert set(f.channels())==({'R','G','B','A','Z','ZBack'} if name=='merged' else {'R','G','B','A'})
    print('SDK verified routed deep pass channels and inherited chromaticities/timeCode')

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

# Same authored native utility samples in SDK NONE scanline and ZIPS tile
# containers. A repeated band compresses strongly, PRNG-native 32-bit words
# in another band cannot profitably compress, and the clipped bottom/right
# corner is a single real sample (count and chosen UINT payload raw fallback).
ZIPS_SIZE=(65,5)
ZIPS_ORIGIN=(-7,11)
ZIPS_TILE=(32,2)
ZIPS_DISPLAY=((-10,8),(60,16))
ZIPS_NAMES=('object.ID','utility.half','utility.float')
def zips_arrays():
    w,h=ZIPS_SIZE
    channels={n:np.empty((h,w),dtype=object) for n in ZIPS_NAMES}
    rng=np.random.default_rng(20261227)
    for y in range(h):
        for x in range(w):
            count=(4 if x<64 else 0) if y<4 else int(x==64)
            if not count:
                for a in channels.values(): a[y,x]=None
                continue
            ids=(np.full(count,0xdeadbeef,dtype=np.uint32) if y<2 else
                 rng.integers(0,2**32,count,dtype=np.uint32))
            if y==4: ids[0]=0xffffffff
            half=np.resize(np.array([0x8000,0x7e11,0x0001,0x3c00],dtype=np.uint16),count)
            bits=np.resize(np.array([0x7fc01234,0x80000000,0xff800000,0x00000001],dtype=np.uint32),count)
            channels['object.ID'][y,x]=ids
            channels['utility.half'][y,x]=half.view(np.float16)
            channels['utility.float'][y,x]=bits.view(np.float32)
    return channels

def make_zips_output(base):
    arrays=zips_arrays();parts=[];w,h=ZIPS_SIZE;x,y=ZIPS_ORIGIN
    for codec,tile,name in [(exr.NO_COMPRESSION,None,'SDK raw scanlines'),(exr.ZIPS_COMPRESSION,ZIPS_TILE,'SDK compressed tiles')]:
        hdr={'type':exr.deeptile if tile else exr.deepscanline,'compression':codec,
             'dataWindow':(np.array([x,y],np.int32),np.array([x+w-1,y+h-1],np.int32)),
             'displayWindow':tuple(np.array(v,np.int32) for v in ZIPS_DISPLAY),
             'worldToCamera':np.eye(4,dtype=np.float32),'timeCode':shot_time(),
             'colorInteropID':'data','studio.sampleDictionary':'exact ZIPS native utility words'}
        if tile:
            td=exr.TileDescription();td.xSize,td.ySize=tile;hdr['tiles']=td
        chans={n:exr.Channel(n,a,1,1,n=='object.ID') for n,a in arrays.items()}
        parts.append(exr.Part(hdr,chans,name))
    exr.File(parts).write(str(base/'zips_output.exr'))

def verify_zips_output(source,base):
    import struct,zlib
    w,h=ZIPS_SIZE;x,y=ZIPS_ORIGIN;arrays=zips_arrays()
    def check(hdr,chans,names,codec,kind):
        assert hdr['type']==kind and hdr['compression']==codec
        assert tuple(hdr['dataWindow'][0])==(x,y) and tuple(hdr['dataWindow'][1])==(x+w-1,y+h-1)
        assert tuple(map(tuple,hdr['displayWindow']))==ZIPS_DISPLAY
        assert hdr['colorInteropID']=='data' and hdr['studio.sampleDictionary']=='exact ZIPS native utility words'
        assert set(chans)==set(names)
        for n in names:
            c=chans[n];want=arrays[n];assert c.pLinear==(n=='object.ID')
            for p in np.ndindex(want.shape):
                a,b=c.pixels[p],want[p]
                if b is None: assert a is None
                else:
                    assert a.dtype==b.dtype
                    dtype=np.uint16 if n=='utility.half' else np.uint32
                    np.testing.assert_array_equal(a.view(dtype),b.view(dtype))
    with exr.File(str(source),separate_channels=True) as f:
        for i,p in enumerate(f.parts):
            check(p.header,p.channels,ZIPS_NAMES,[exr.NO_COMPRESSION,exr.ZIPS_COMPRESSION][i],[exr.deepscanline,exr.deeptile][i])
    for name,names,codec,kind in [('scan_none',ZIPS_NAMES,exr.NO_COMPRESSION,exr.deepscanline),
                                  ('scan_zips',ZIPS_NAMES,exr.ZIPS_COMPRESSION,exr.deepscanline),
                                  ('tile_zips',ZIPS_NAMES,exr.ZIPS_COMPRESSION,exr.deeptile),
                                  ('tile_ids',('object.ID',),exr.ZIPS_COMPRESSION,exr.deeptile)]:
        with exr.File(str(base/(name+'.exr')),separate_channels=True) as f:
            check(f.header(),f.channels(),names,codec,kind)
    assert (base/'scan_zips.exr').stat().st_size<(base/'scan_none.exr').stat().st_size
    # Independently read the on-disk header/table and actual separate zlib
    # blocks from the Kimo-written selected ID tiles. Do not infer compression
    # from the compression header alone, including mixed raw fallback cases.
    b=(base/'tile_ids.exr').read_bytes();off=8
    while b[off]:
        off=b.index(0,off)+1;off=b.index(0,off)+1
        size=struct.unpack_from('<I',b,off)[0];off+=4+size
    off+=1
    tw,th=ZIPS_TILE;nx=(w+tw-1)//tw;ny=(h+th-1)//th
    outcomes={'compressed_counts':0,'compressed_samples':0,'raw_counts':0,'raw_samples':0,'empty_samples':0}
    def unpack(packed,n):
        if len(packed)==n: return packed
        d=bytearray(zlib.decompress(packed));assert len(d)==n
        for i in range(1,n): d[i]=(d[i]+d[i-1]-128)%256
        raw=bytearray(n);raw[::2]=d[:(n+1)//2];raw[1::2]=d[(n+1)//2:];return bytes(raw)
    for i in range(nx*ny):
        q=struct.unpack_from('<Q',b,off+8*i)[0]
        tx,ty,lx,ly,cn,pn,rn=struct.unpack_from('<iiiiQQQ',b,q)
        assert (tx,ty,lx,ly)==(i%nx,i//nx,0,0)
        cw=min(tw,w-tx*tw);ch=min(th,h-ty*th);expected_count_bytes=cw*ch*4
        assert 0<cn<=expected_count_bytes and 0<=pn<=rn
        counts=unpack(b[q+40:q+40+cn],expected_count_bytes)
        payload=unpack(b[q+40+cn:q+40+cn+pn],rn)
        want_counts=[];want_payload=[]
        for yy in range(ty*th,ty*th+ch):
            cumulative=0
            for xx in range(tx*tw,tx*tw+cw):
                a=arrays['object.ID'][yy,xx]
                if a is not None: cumulative+=len(a);want_payload.extend(a.tolist())
                want_counts.append(cumulative)
        assert counts==np.asarray(want_counts,dtype='<u4').tobytes()
        assert payload==np.asarray(want_payload,dtype='<u4').tobytes()
        outcomes['raw_counts' if cn==expected_count_bytes else 'compressed_counts']+=1
        outcomes['empty_samples' if rn==0 else ('raw_samples' if pn==rn else 'compressed_samples')]+=1
    assert all(outcomes.values()),outcomes
    print('SDK and independent raw zlib decoded every typed original deep word with exact counts/order/window; actual chunk coverage:',outcomes)

# Real intentionally shifted parts with different independent camera
# metadata and decreasing physical chunk order; DATA utility parts in
# raw_channels.exr share only the SDK-required display/aspect/timeCode.
ASSEMBLE_DISPLAY=((-4,0),(10,8))
ASSEMBLE_MAIN=[('data.zips','raw_channels.exr',0,[LONG_ATTR,'studio.sampleScale']),
               ('surface beauty','assemble_parts.exr',1,['studio.sampleDictionary']),
               ('data.rle','raw_channels.exr',1,[LONG_ATTR]),
               ('volume beauty','assemble_parts.exr',2,['studio.sampleDictionary'])]
ASSEMBLE_INHERIT=[('raw data','raw_channels.exr',2,[LONG_ATTR]),
                  ('linear beauty','assemble_optional.exr',0,['studio.sampleDictionary'])]

def make_assembly_sources(base):
    # Unselected flat preview is genuine standard ZIP in a mixed multipart
    # source, not an output part or a fake deep raster.
    display=tuple(np.array(v,np.int32) for v in ASSEMBLE_DISPLAY)
    preview=exr.Part({'compression':exr.ZIP_COMPRESSION,'type':exr.scanlineimage,
        'displayWindow':display,'timeCode':shot_time()},
        {'preview.ID':np.arange(6,dtype=np.uint32).reshape(2,3)},'flat preview')
    def plate(grid,origin,tile,codec,name,camera_x,when=True,chroma=None,conflict=False):
        p=tiled_part(grid,origin,codec,tile,name,order=exr.DECREASING_Y)
        hdr=dict(p.header);hdr['displayWindow']=display
        camera=np.eye(4,dtype=np.float32);camera[3,0]=camera_x;hdr['worldToCamera']=camera
        if when:
            time=shot_time()
            if conflict:time.frame=9
            hdr['timeCode']=time
        if chroma:hdr['chromaticities']=chroma
        hdr['studio.sampleDictionary']='original native plate '+name
        return exr.Part(hdr,{n:exr.Channel(n,c.pixels,1,1,c.pLinear) for n,c in p.channels.items()},name)
    beauty=plate(tile_grid(3,5),(3,1),None,exr.NO_COMPRESSION,'original surface plate',2.)
    volume=plate(A,(-3,4),(3,2),exr.NO_COMPRESSION,'original volume plate',-3.)
    exr.File([preview,beauty,volume]).write(str(base/'assemble_parts.exr'))
    optional=plate(B,(4,2),(2,1),exr.ZIPS_COMPRESSION,'original optional tags',4.,False,CHROMA)
    exr.File([optional]).write(str(base/'assemble_optional.exr'))
    conflict=plate(B,(4,2),None,exr.ZIPS_COMPRESSION,'original contradictory frame',4.,True,None,True)
    exr.File([conflict]).write(str(base/'assemble_conflict.exr'))

def packed_deep_parts(path):
    # Independent direct EXR byte parser. The official SDK independently
    # decodes sample arrays below; this parser proves actual originally stored
    # payload bytes, chunk coordinates and new multipart prefix/order.
    import struct
    b=path.read_bytes();flags=struct.unpack_from('<I',b,4)[0];multi=bool(flags&0x1000);at=8;headers=[]
    while True:
        h={}
        while b[at]:
            end=b.index(0,at);key=b[at:end];at=end+1
            end=b.index(0,at);typ=b[at:end];at=end+1
            n=struct.unpack_from('<I',b,at)[0];at+=4;h[key]=(typ,b[at:at+n]);at+=n
        at+=1
        if not h:break
        headers.append(h)
        if not multi:break
    counts=[struct.unpack('<i',h[b'chunkCount'][1])[0] for h in headers]
    offsets=struct.unpack_from('<'+'Q'*sum(counts),b,at)
    result=[];k=0
    for j,h in enumerate(headers):
        chunks=[];typ=h[b'type'][1]
        for off in offsets[k:k+counts[j]]:
            p=off
            if multi:
                part=struct.unpack_from('<I',b,p)[0];p+=4;assert part==j
            if typ in (b'deepscanline',b'deeptile'):
                coord_len=16 if typ==b'deeptile' else 4
                coords=b[p:p+coord_len];p+=coord_len
                cn,pn,rn=struct.unpack_from('<QQQ',b,p);p+=24
                chunks.append((coords,cn,pn,rn,b[p:p+cn+pn]))
        result.append((h,chunks));k+=counts[j]
    return flags,headers,offsets,result

def verify_assembly(source,base):
    for output,selection,inherit in [('assembled',ASSEMBLE_MAIN,False),('inherited',ASSEMBLE_INHERIT,True)]:
        path=base/(output+'.exr');flags,headers,offsets,packed=packed_deep_parts(path)
        assert flags&0x1800==0x1800 and len(headers)==len(selection)
        assert all(a<b for a,b in zip(offsets,offsets[1:]))
        with exr.File(str(path),separate_channels=True) as dst:
            assert len(dst.parts)==len(selection)
            for j,(name,filename,part,keys) in enumerate(selection):
                src_path=source/filename;_,_,_,original=packed_deep_parts(src_path)
                sh,ss=original[part];dh,ds=packed[j]
                assert ds==ss,(output,name,'packed bytes changed')
                assert dh[b'name'][1].decode()==name and dh[b'lineOrder'][1]==b'\0'
                for key in [b'channels',b'dataWindow',b'displayWindow',b'pixelAspectRatio',b'screenWindowWidth',b'screenWindowCenter',b'compression',b'version',b'type',b'chunkCount',b'tiles',b'worldToCamera',b'worldToNDC',b'colorInteropID',b'view']+[k.encode() for k in keys]:
                    assert dh.get(key)==sh.get(key),(output,name,key)
                assert dh.get(b'deepImageState') is None and dh.get(b'acesImageContainerFlag') is None
                if not inherit:
                    assert dh.get(b'timeCode')==sh.get(b'timeCode') and dh.get(b'chromaticities')==sh.get(b'chromaticities')
                else:
                    assert all(h.get(b'timeCode')==dh.get(b'timeCode') and h.get(b'chromaticities')==dh.get(b'chromaticities') for h in headers)
                    assert dh.get(b'timeCode') is not None and dh.get(b'chromaticities') is not None
                with exr.File(str(src_path),separate_channels=True) as original_sdk:
                    a,b=original_sdk.parts[part],dst.parts[j]
                    assert b.name()==name and b.header['lineOrder']==exr.INCREASING_Y
                    assert a.header['type']==b.header['type'] and a.header['compression']==b.header['compression']
                    assert list(a.channels)==list(b.channels)
                    for n,c in a.channels.items():
                        d=b.channels[n];assert c.pLinear==d.pLinear and c.pixels.shape==d.pixels.shape
                        for pos in np.ndindex(c.pixels.shape):
                            x,y=c.pixels[pos],d.pixels[pos]
                            if x is None:assert y is None
                            else:
                                assert y.dtype==x.dtype
                                dtype=np.uint16 if x.dtype==np.float16 else np.uint32
                                np.testing.assert_array_equal(x.view(dtype),y.view(dtype))
    print('Official SDK verified actual named multipart original codecs/windows/types/order and every native sample bit; independent byte parser verified exact original packed blocks and complete part-index/offset ordering')

if __name__=='__main__':
    p=argparse.ArgumentParser(); g=p.add_mutually_exclusive_group(required=True)
    g.add_argument('--generate',type=Path);g.add_argument('--verify',type=Path);g.add_argument('--verify-multipart',type=Path);g.add_argument('--verify-tiled',type=Path);g.add_argument('--verify-routed',type=Path);g.add_argument('--verify-stack',type=Path);g.add_argument('--verify-subset',type=Path);g.add_argument('--verify-color',type=Path);g.add_argument('--verify-raw',type=Path);g.add_argument('--verify-join',type=Path);g.add_argument('--verify-density',type=Path);g.add_argument('--verify-visibility',type=Path);g.add_argument('--verify-id-mattes',type=Path);g.add_argument('--verify-contributions',type=Path);g.add_argument('--verify-contribution-cancel',type=Path);g.add_argument('--verify-id-mask',type=Path);g.add_argument('--verify-zips-output',type=Path);g.add_argument('--verify-assembly',type=Path);p.add_argument('--raw-source',type=Path);p.add_argument('--matte-source',type=Path)
    args=p.parse_args()
    if args.generate:
        make_multipart(args.generate/'multipart.exr')
        make_tiled(args.generate)
        make_routed(args.generate)
        make_stack(args.generate)
        make_subset(args.generate)
        make_color(args.generate)
        make_raw(args.generate)
        make_zips_output(args.generate)
        make_assembly_sources(args.generate)
        make_join(args.generate)
        make_density(args.generate)
        make_visibility(args.generate)
        make_id_mattes(args.generate)
        make_id_mask_independent(args.generate)
        make_contributions(args.generate)
        make_contribution_cancel(args.generate)
        make_contribution_color_contract(args.generate)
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
    elif args.verify_tiled: verify_tiled(args.verify_tiled)
    elif args.verify_routed: verify_routed(args.verify_routed)
    elif args.verify_stack: verify_stack(args.verify_stack)
    elif args.verify_subset: verify_subset(args.verify_subset)
    elif args.verify_color: verify_color(args.verify_color)
    elif args.verify_raw:
        if args.raw_source is None: p.error("--verify-raw requires --raw-source")
        verify_raw(args.raw_source,args.verify_raw)
    elif args.verify_join:
        if args.raw_source is None: p.error("--verify-join requires --raw-source")
        verify_join(args.raw_source,args.verify_join)
    elif args.verify_density:
        if args.raw_source is None: p.error("--verify-density requires --raw-source")
        verify_density(args.raw_source,args.verify_density)
    elif args.verify_visibility:
        if args.raw_source is None: p.error("--verify-visibility requires --raw-source")
        verify_visibility(args.raw_source,args.verify_visibility)
    elif args.verify_id_mattes:
        if args.raw_source is None: p.error("--verify-id-mattes requires --raw-source")
        verify_id_mattes(args.raw_source,args.verify_id_mattes)
    elif args.verify_contributions:
        if args.raw_source is None: p.error("--verify-contributions requires --raw-source")
        verify_contributions(args.raw_source,args.verify_contributions)
    elif args.verify_contribution_cancel:
        if args.raw_source is None: p.error("--verify-contribution-cancel requires --raw-source")
        verify_contribution_cancel(args.raw_source,args.verify_contribution_cancel)
    elif args.verify_id_mask:
        if args.raw_source is None or args.matte_source is None:p.error("--verify-id-mask requires --raw-source and --matte-source")
        verify_id_mask(args.raw_source,args.matte_source,args.verify_id_mask)
    elif args.verify_zips_output:
        if args.raw_source is None: p.error("--verify-zips-output requires --raw-source")
        verify_zips_output(args.raw_source,args.verify_zips_output)
    elif args.verify_assembly:
        if args.raw_source is None:p.error("--verify-assembly requires --raw-source fixture directory")
        verify_assembly(args.raw_source,args.verify_assembly)
    else: verify(args.verify)

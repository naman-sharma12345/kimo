"""Independent Euclidean feather oracle on densely projected reference contours.

Uses analytic line segment distance and scanline parity, evaluated on a 64^2
grid for selected whole pixels. No native output is used to select test cells.
The input contours are independently sampled reference Beziers, not the
production renderer's adaptive flattened paths.
"""
import numpy as np


def selected_cells(polygons, w, h):
    cells = set()
    for polygon in polygons:
        prev = np.roll(polygon, 1, axis=0)
        v = polygon-prev
        l = np.linalg.norm(v, axis=1)
        arc = np.cumsum(l)
        for k in range(16):
            i = min(len(polygon)-1, np.searchsorted(arc, arc[-1]*(k+.37)/16))
            if l[i] == 0:
                continue
            p = (polygon[i]+prev[i])*.5
            normal = np.array([-v[i,1], v[i,0]])/l[i]
            off = (-4.7, -2.1, -.6, 0., .6, 2.2, 4.9)[k % 7]
            x,y = np.floor(p+normal*off).astype(int)
            if 0<=x<w and 0<=y<h:
                cells.add((int(x), int(y)))
    cells.update([(0,0), (w-1,h-1), (w-1,0), (0,h-1)])
    return sorted(cells)


def pixel_oracle(polygons, cells, inner=3., outer=4., n=64):
    aa = np.concatenate([np.roll(p,1,axis=0) for p in polygons])
    bb = np.concatenate(polygons)
    dd = bb-aa
    lens = np.sum(dd*dd,axis=1)
    keep = lens>0
    aa, bb, dd, lens = aa[keep], bb[keep], dd[keep], lens[keep]
    result = []
    offsets = (np.arange(n)+.5)/n
    for x,y in cells:
        # Nearest distance varies by <=half a pixel diagonal across a cell.
        # An edge farther than the center minimum plus a full pixel diagonal
        # cannot minimize distance at any point in this cell. Filter by exact
        # point-to-segment distance, not sampled vertices.
        q = np.array([x+.5,y+.5])-aa
        u = np.clip(np.sum(q*dd,axis=1)/lens,0,1)
        dist = np.linalg.norm(q-u[:,None]*dd,axis=1)
        eligible = dist <= dist.min()+np.sqrt(2)+1e-10
        a, d, l = aa[eligible], dd[eligible], lens[eligible]
        xx = x+offsets
        total = 0.
        for yy in y+offsets:
            hits = (aa[:,1]>yy) != (bb[:,1]>yy)
            crossed = aa[hits,0] + dd[hits,0]*((yy-aa[hits,1])/dd[hits,1])
            inside = (np.searchsorted(np.sort(crossed),xx,side="right")%2).astype(bool)
            dx = xx[:,None]-a[None,:,0]
            dy = yy-a[:,1]
            along = np.clip((dx*d[:,0]+dy*d[:,1])/l,0,1)
            near = np.sqrt(np.min((dx-along*d[:,0])**2+(dy-along*d[:,1])**2,axis=1))
            t = np.clip((outer+np.where(inside,near,-near))/(inner+outer),0,1)
            total += np.sum(t*t*(3-2*t))
        result.append(total/(n*n))
    return np.asarray(result)

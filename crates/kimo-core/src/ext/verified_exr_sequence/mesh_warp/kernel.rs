//! Reviewable piecewise-affine image warp. The source is a fixed regular
//! UV grid with shared indexed vertices. Each full destination frame is
//! supplied by the artist. Clip source reconstruction patches to actual
//! triangles, carry affine UV through destination pixel clipping, and
//! integrate the four associated bilinear bases by exact positive
//! polynomial moments. Independent directed boundary integration audits
//! geometric seams; neither source color nor alpha determines that audit.
use crate::{guard, resource_limits};
#[path = "kernel/shutter.rs"]
mod shutter;
pub(super) use shutter::{raster_shutter, validate_motion};
#[path = "kernel/retime.rs"]
pub(super) mod retime;
#[path = "kernel/rolling_scan.rs"]
pub(super) mod rolling_scan;
pub(super) type P = [f64; 2];
const MAX_WORK: usize = 160_000_000;
const MAX_CANVAS: usize = 8_388_608;
const MAX_TEXTURE: usize = 1_048_576;
const MAX_VERT: usize = 16;
const EDGE_EPS: f64 = 1e-9;
const AREA_CLOSURE: f64 = 2e-9;

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn orient(a: P, b: P, c: P) -> f64 {
    cross(sub(b, a), sub(c, a))
}
fn signed(a: P, b: P, c: P) -> i32 {
    let u = sub(b, a);
    let v = sub(c, a);
    let z = cross(u, v);
    // Conservative ambiguity band for a robust *admission* profile;
    // near-collinear nonshared contact is refused, not repaired.
    let tol = EDGE_EPS + 64. * f64::EPSILON * (u[0].abs() * v[1].abs() + u[1].abs() * v[0].abs());
    if z > tol {
        1
    } else if z < -tol {
        -1
    } else {
        0
    }
}
fn spend(w: &mut usize, n: usize) -> Result<(), String> {
    *w = w
        .checked_sub(n)
        .ok_or("mesh warp analytic work budget exceeded")?;
    Ok(())
}
fn bounds(p: &[P]) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for q in p {
        b[0] = b[0].min(q[0]);
        b[1] = b[1].min(q[1]);
        b[2] = b[2].max(q[0]);
        b[3] = b[3].max(q[1]);
    }
    b
}
fn box_overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] + EDGE_EPS
        && b[0] <= a[2] + EDGE_EPS
        && a[1] <= b[3] + EDGE_EPS
        && b[1] <= a[3] + EDGE_EPS
}
fn contact(a: P, b: P, c: P, d: P) -> bool {
    box_overlap(bounds(&[a, b]), bounds(&[c, d]))
        && signed(a, b, c) * signed(a, b, d) <= 0
        && signed(c, d, a) * signed(c, d, b) <= 0
}
fn in_triangle(a: [P; 3], p: P) -> bool {
    (0..3).all(|j| signed(a[j], a[(j + 1) % 3], p) >= 0)
}
#[derive(Clone, Copy)]
struct Tri {
    ids: [usize; 3],
    dst: [P; 3],
    src: [P; 3],
    bounds: [f64; 4],
}
pub(super) struct Mesh {
    triangles: Vec<Tri>,
    boundary: Vec<P>,
    bounds: [f64; 4],
    topology_work: usize,
}
impl Mesh {
    pub(super) fn topology_work(&self) -> usize {
        self.topology_work
    }
}

fn pair_admitted(a: &Tri, b: &Tri, points: &[P]) -> bool {
    let common = a
        .ids
        .iter()
        .copied()
        .filter(|i| b.ids.contains(i))
        .collect::<Vec<_>>();
    if common.len() == 3 {
        return false;
    }
    if common.len() == 2 {
        let c = a.ids.iter().find(|i| !common.contains(i)).unwrap();
        let d = b.ids.iter().find(|i| !common.contains(i)).unwrap();
        // Neighbors sharing an indexed edge must be in opposite open
        // halfplanes; positivity alone is not used to accept overlap.
        return signed(points[common[0]], points[common[1]], points[*c])
            * signed(points[common[0]], points[common[1]], points[*d])
            == -1;
    }
    for i in 0..3 {
        if !common.contains(&a.ids[i]) && in_triangle(b.dst, a.dst[i]) {
            return false;
        }
        if !common.contains(&b.ids[i]) && in_triangle(a.dst, b.dst[i]) {
            return false;
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            let ai = [a.ids[i], a.ids[(i + 1) % 3]];
            let bj = [b.ids[j], b.ids[(j + 1) % 3]];
            if let Some(shared) = ai.into_iter().find(|v| bj.contains(v)) {
                let u = points[ai.into_iter().find(|v| *v != shared).unwrap()];
                let v = points[bj.into_iter().find(|v| *v != shared).unwrap()];
                let p = points[shared];
                if signed(p, u, v) == 0 {
                    let a = sub(u, p);
                    let b = sub(v, p);
                    if a[0] * b[0] + a[1] * b[1] > 0. {
                        return false;
                    }
                }
            } else if contact(points[ai[0]], points[ai[1]], points[bj[0]], points[bj[1]]) {
                return false;
            }
        }
    }
    true
}
pub(super) fn validate(
    cols: usize,
    rows: usize,
    points: &[P],
    tw: usize,
    th: usize,
    w: usize,
    h: usize,
) -> Result<Mesh, String> {
    if !(2..=17).contains(&cols)
        || !(2..=17).contains(&rows)
        || cols * rows != points.len()
        || tw.checked_mul(th).is_none_or(|n| n == 0 || n > MAX_TEXTURE)
        || w.checked_mul(h).is_none_or(|n| {
            n == 0 || n > MAX_CANVAS || n as u64 > resource_limits::current().max_pixels
        })
    {
        return Err(
            "mesh warp bounded source/destination raster or 2..17 shared grid dimensions invalid"
                .into(),
        );
    }
    let extent = 16. * w.max(h) as f64;
    if points
        .iter()
        .flatten()
        .any(|v| !v.is_finite() || v.abs() > extent)
    {
        return Err("mesh warp destination vertices outside bounded finite raster extent".into());
    }
    let mut work = MAX_WORK;
    for (i, &a) in points.iter().enumerate() {
        for &b in &points[..i] {
            spend(&mut work, 1)?;
            if (a[0] - b[0]).hypot(a[1] - b[1]) <= EDGE_EPS {
                return Err("mesh warp different indexed vertices touch or coincide".into());
            }
        }
    }
    let mut triangles = Vec::with_capacity(2 * (cols - 1) * (rows - 1));
    let source = |i: usize| {
        [
            (i % cols) as f64 * tw as f64 / (cols - 1) as f64,
            (i / cols) as f64 * th as f64 / (rows - 1) as f64,
        ]
    };
    for y in 0..rows - 1 {
        for x in 0..cols - 1 {
            let a = y * cols + x;
            for ids in [[a, a + 1, a + cols + 1], [a, a + cols + 1, a + cols]] {
                let dst = ids.map(|i| points[i]);
                let e = sub(dst[1], dst[0]);
                let f = sub(dst[2], dst[0]);
                let g = sub(dst[2], dst[1]);
                let edge = e[0].hypot(e[1]).max(f[0].hypot(f[1])).max(g[0].hypot(g[1]));
                if signed(dst[0], dst[1], dst[2]) != 1
                    || orient(dst[0], dst[1], dst[2]) <= 1e-10 * edge * edge
                {
                    return Err(
                        "mesh warp triangle folds, degenerates or has unresolved orientation"
                            .into(),
                    );
                }
                triangles.push(Tri {
                    ids,
                    dst,
                    src: ids.map(source),
                    bounds: bounds(&dst),
                });
            }
        }
    }
    for (i, a) in triangles.iter().enumerate() {
        guard::check();
        for b in &triangles[..i] {
            spend(&mut work, 1)?;
            if box_overlap(a.bounds, b.bounds) {
                spend(&mut work, 64)?;
                if !pair_admitted(a, b, points) {
                    return Err("mesh warp triangle overlap or non-indexed contact".into());
                }
            }
        }
    }
    let mut boundary = Vec::new();
    boundary.extend((0..cols).map(|x| points[x]));
    boundary.extend((1..rows).map(|y| points[y * cols + cols - 1]));
    boundary.extend((0..cols - 1).rev().map(|x| points[(rows - 1) * cols + x]));
    boundary.extend((1..rows - 1).rev().map(|y| points[y * cols]));
    for i in 0..boundary.len() {
        for j in 0..i {
            spend(&mut work, 1)?;
            if j + 1 == i || (j == 0 && i + 1 == boundary.len()) {
                continue;
            }
            if contact(
                boundary[i],
                boundary[(i + 1) % boundary.len()],
                boundary[j],
                boundary[(j + 1) % boundary.len()],
            ) {
                return Err("mesh warp destination boundary self-intersects or touches".into());
            }
        }
    }
    Ok(Mesh {
        triangles,
        boundary,
        bounds: bounds(points),
        topology_work: MAX_WORK - work,
    })
}

#[derive(Clone, Copy, Default)]
struct V {
    p: P,
    uv: P,
}
#[derive(Clone, Copy)]
struct Poly {
    v: [V; MAX_VERT],
    n: usize,
}
impl Poly {
    fn new() -> Self {
        Self {
            v: [V::default(); MAX_VERT],
            n: 0,
        }
    }
    fn push(&mut self, v: V) -> Result<(), String> {
        if v.p.iter().chain(v.uv.iter()).any(|x| !x.is_finite()) {
            return Err("mesh warp nonfinite clipped vertex".into());
        }
        if self.n > 0 && self.v[self.n - 1].p == v.p {
            if self.v[self.n - 1]
                .uv
                .iter()
                .zip(v.uv)
                .any(|(a, b)| (*a - b).abs() > 2e-9)
            {
                return Err("mesh warp coincident clipped UV mismatch".into());
            }
            return Ok(());
        }
        if self.n == MAX_VERT {
            return Err("mesh warp clipped polygon exceeds vertex cap".into());
        }
        self.v[self.n] = v;
        self.n += 1;
        Ok(())
    }
    fn close(&mut self) -> Result<(), String> {
        if self.n > 1 && self.v[0].p == self.v[self.n - 1].p {
            if self.v[0]
                .uv
                .iter()
                .zip(self.v[self.n - 1].uv)
                .any(|(a, b)| (*a - b).abs() > 2e-9)
            {
                return Err("mesh warp closed coincident UV mismatch".into());
            }
            self.n -= 1;
        }
        Ok(())
    }
    fn b(&self) -> [f64; 4] {
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for v in &self.v[..self.n] {
            let [x, y] = v.p;
            b[0] = b[0].min(x);
            b[1] = b[1].min(y);
            b[2] = b[2].max(x);
            b[3] = b[3].max(y);
        }
        b
    }
    fn clip(&self, axis: usize, k: f64, sign: f64, work: &mut usize) -> Result<Self, String> {
        spend(work, self.n + 1)?;
        let mut out = Self::new();
        if self.n < 3 {
            return Ok(out);
        }
        for i in 0..self.n {
            let a = self.v[i];
            let b = self.v[(i + 1) % self.n];
            let da = sign * (a.p[axis] - k);
            let db = sign * (b.p[axis] - k);
            if da >= 0. {
                out.push(a)?;
            }
            if (da >= 0.) != (db >= 0.) {
                let f = da / (da - db);
                if !(0. ..=1.).contains(&f) {
                    return Err("mesh warp unresolved polygon intersection".into());
                }
                let mut p = std::array::from_fn(|j| (b.p[j] - a.p[j]).mul_add(f, a.p[j]));
                p[axis] = k; // common exact destination/source clipping boundary
                let uv = std::array::from_fn(|j| (b.uv[j] - a.uv[j]).mul_add(f, a.uv[j]));
                out.push(V { p, uv })?;
            }
        }
        out.close()?;
        Ok(out)
    }
    fn rect(mut self, r: [f64; 4], work: &mut usize) -> Result<Self, String> {
        for j in 0..4 {
            self = self.clip(j % 2, r[j], if j < 2 { 1. } else { -1. }, work)?;
        }
        Ok(self)
    }
}
fn axis(n: usize, i: usize) -> f64 {
    if i == 0 {
        0.
    } else if i == n + 1 {
        n as f64
    } else {
        i as f64 - 0.5
    }
}
fn patch_range(n: usize, a: f64, b: f64) -> (usize, usize) {
    (
        (a + 0.5).floor().clamp(0., n as f64) as usize,
        (b + 0.5).floor().clamp(0., n as f64) as usize + 1,
    )
}
fn samples(n: usize, i: usize) -> [usize; 2] {
    [i.saturating_sub(1).min(n - 1), i.min(n - 1)]
}
fn map_patch(tri: &Tri, poly: &Poly, uv: [f64; 4]) -> Result<Poly, String> {
    let mut out = Poly::new();
    let s = tri.src;
    let du = sub(s[1], s[0]);
    let dv = sub(s[2], s[0]);
    let den = cross(du, dv);
    for v in &poly.v[..poly.n] {
        let q = sub(v.p, s[0]);
        let l = cross(q, dv) / den;
        let m = cross(du, q) / den;
        let l0 = 1. - l - m;
        if [l, m, l0]
            .iter()
            .any(|x| !(-2e-10..=1. + 2e-10).contains(x))
        {
            return Err("mesh warp source polygon escaped its indexed triangle".into());
        }
        let mut p =
            std::array::from_fn(|i| tri.dst[0][i] * l0 + tri.dst[1][i] * l + tri.dst[2][i] * m);
        if let Some(i) = s.iter().position(|x| *x == v.p) {
            p = tri.dst[i];
        }
        let u = (v.p[0] - uv[0]) / (uv[2] - uv[0]);
        let v0 = (v.p[1] - uv[1]) / (uv[3] - uv[1]);
        if [u, v0].iter().any(|x| !(-2e-10..=1. + 2e-10).contains(x)) {
            return Err("mesh warp clipped source sample escaped reconstruction cell".into());
        }
        out.push(V {
            p,
            uv: [u.clamp(0., 1.), v0.clamp(0., 1.)],
        })?;
    }
    out.close()?;
    Ok(out)
}

#[derive(Clone, Copy, Default)]
struct Sum {
    sum: f64,
    rest: f64,
}
impl Sum {
    fn add(&mut self, v: f64) {
        let t = self.sum + v;
        self.rest += if self.sum.abs() >= v.abs() {
            (self.sum - t) + v
        } else {
            (v - t) + self.sum
        };
        self.sum = t;
    }
    fn get(self) -> f64 {
        self.sum + self.rest
    }
}
#[derive(Clone, Copy, Default)]
struct Acc {
    area: Sum,
    alpha: Sum,
    rgb: [Sum; 3],
}
impl Acc {
    fn add(&mut self, a: f64, t: &[f32]) {
        self.area.add(a);
        let z = a * f64::from(t[3]);
        self.alpha.add(z);
        for j in 0..3 {
            self.rgb[j].add(z * f64::from(t[j]));
        }
    }
}
fn weights(v: [V; 3], area: f64) -> Result<[f64; 4], String> {
    let u = v.map(|p| p.uv[0]);
    let t = v.map(|p| p.uv[1]);
    if u.iter()
        .chain(t.iter())
        .any(|x| !(-2e-9..=1. + 2e-9).contains(x))
    {
        return Err("mesh warp destination clip UV escaped reconstruction cell".into());
    }
    let u = u.map(|v| v.clamp(0., 1.));
    let t = t.map(|v| v.clamp(0., 1.));
    let c = u.map(|x| 1. - x);
    let d = t.map(|x| 1. - x);
    // On a uniformly sampled triangle, E[lambda_i^2]=1/6 and
    // E[lambda_i lambda_j]=1/12 for i!=j. All terms are nonnegative.
    let f = |a: [f64; 3], b: [f64; 3]| {
        (a.iter().sum::<f64>() * b.iter().sum::<f64>()
            + a.into_iter().zip(b).map(|(x, y)| x * y).sum::<f64>())
            * area
            / 12.
    };
    let w = [f(c, d), f(u, d), f(u, t), f(c, t)];
    let total = w.iter().sum::<f64>();
    if !total.is_finite() || total <= 0. || (total / area - 1.).abs() > 2e-12 {
        return Err("mesh warp analytic bilinear basis closure unresolved".into());
    }
    Ok(w.map(|v| v * (area / total)))
}
fn canvas_box(b: [f64; 4], w: usize, h: usize) -> [usize; 4] {
    [
        b[0].floor().clamp(0., w as f64) as usize,
        b[1].floor().clamp(0., h as f64) as usize,
        b[2].ceil().clamp(0., w as f64) as usize,
        b[3].ceil().clamp(0., h as f64) as usize,
    ]
}
fn clip_mean(mut a: f64, mut b: f64) -> f64 {
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if b <= 0. {
        return 0.;
    }
    if a >= 1. {
        return 1.;
    }
    if a >= 0. && b <= 1. {
        return (a + b) * 0.5;
    }
    let lo = a.max(0.);
    let hi = b.min(1.);
    let ramp = if hi > lo {
        (hi - lo) * (hi + lo) * 0.5
    } else {
        0.
    };
    let plateau = (b - a.max(1.)).max(0.);
    (ramp + plateau) / (b - a)
}
fn range_add(row: &mut [Sum], lo: usize, hi: usize, value: f64) {
    if lo < hi {
        row[lo].add(value);
        if hi < row.len() {
            row[hi].add(-value);
        }
    }
}
// Exact independent directed-boundary integral via Green's theorem:
// in pixel x, integral over its y slab of clamp(x_edge(y)-x,0,1) dy.
// Horizontal edges contribute zero. Full-left ranges use row differences;
// ramp contributions use positive analytic linear clipping, not mesh
// triangles, reconstruction polygons, UVs, or alpha.
fn coverage(
    mesh: &Mesh,
    canvas: [usize; 4],
    diff: &mut [Sum],
    work: &mut usize,
) -> Result<(), String> {
    let [x0, y0, x1, y1] = canvas;
    let rw = x1 - x0;
    if rw == 0 || y1 == y0 {
        return Ok(());
    }
    let p = &mesh.boundary;
    for i in 0..p.len() {
        let mut a = p[i];
        let mut b = p[(i + 1) % p.len()];
        if a[1] == b[1] {
            continue;
        }
        let sign = if a[1] < b[1] {
            1.
        } else {
            std::mem::swap(&mut a, &mut b);
            -1.
        };
        let yl = (a[1].floor().max(y0 as f64).min(y1 as f64)) as usize;
        let yh = (b[1].ceil().max(y0 as f64).min(y1 as f64)) as usize;
        for y in yl..yh {
            guard::check();
            let lo = a[1].max(y as f64);
            let hi = b[1].min(y as f64 + 1.);
            if hi <= lo {
                continue;
            }
            let dx = b[0] - a[0];
            let sa = dx.mul_add((lo - a[1]) / (b[1] - a[1]), a[0]);
            let sb = dx.mul_add((hi - a[1]) / (b[1] - a[1]), a[0]);
            let xl = sa.min(sb).floor().clamp(x0 as f64, x1 as f64) as usize;
            let xh = sa.max(sb).ceil().clamp(x0 as f64, x1 as f64) as usize;
            let value = sign * (hi - lo);
            let row = &mut diff[(y - y0) * rw..(y - y0 + 1) * rw];
            spend(work, 3 + xh - xl)?;
            range_add(row, 0, xl - x0, value);
            for x in xl..xh {
                let t = clip_mean(sa - x as f64, sb - x as f64);
                if !(0. ..=1. + 2e-12).contains(&t) {
                    return Err("mesh warp independent boundary area unresolved".into());
                }
                range_add(row, x - x0, x - x0 + 1, value * t);
            }
        }
    }
    Ok(())
}
pub(super) struct ResultFrame {
    pub associated: Vec<f32>,
    pub work: usize,
    pub max_closure: f64,
    pub visible_area: f64,
    pub partial: usize,
    pub full: usize,
}
// The existing raster and the reviewed two-endpoint retime share
// exactly the same source-cell/destination-pixel area accumulation.
// Retime retains the f64 associated accumulators until the temporal
// blend; the original raster's f32 finalization below is unchanged.
struct RasterAccum {
    canvas: [usize; 4],
    acc: Vec<Acc>,
    diff: Vec<Sum>,
    cap: usize,
    work: usize,
}
fn raster_accumulate(
    mesh: &Mesh,
    tw: usize,
    th: usize,
    tex: &[f32],
    w: usize,
    h: usize,
    budget: usize,
    result_bytes_per_pixel: usize,
) -> Result<RasterAccum, String> {
    if tw
        .checked_mul(th)
        .filter(|n| *n > 0 && *n <= MAX_TEXTURE)
        .and_then(|n| n.checked_mul(4))
        != Some(tex.len())
        || tex
            .chunks_exact(4)
            .any(|p| p.iter().any(|x| !x.is_finite()) || !(0. ..=1.).contains(&p[3]))
    {
        return Err(
            "mesh warp requires bounded finite straight FLOAT32 RGBA with physical alpha".into(),
        );
    }
    let canvas = canvas_box(mesh.bounds, w, h);
    let [x0, y0, x1, y1] = canvas;
    let rw = x1 - x0;
    let n = rw
        .checked_mul(y1 - y0)
        .ok_or("mesh warp workspace overflow")?;
    let pixels = w
        .checked_mul(h)
        .filter(|v| {
            *v > 0 && *v <= MAX_CANVAS && *v as u64 <= resource_limits::current().max_pixels
        })
        .ok_or("mesh warp output raster exceeds budget")?;
    let bytes = n
        .checked_mul(std::mem::size_of::<Acc>() + std::mem::size_of::<Sum>())
        .and_then(|v| {
            pixels
                .checked_mul(result_bytes_per_pixel)
                .and_then(|n| v.checked_add(n))
        })
        .ok_or("mesh warp workspace byte overflow")?;
    resource_limits::reserve(bytes)?;
    let mut a = Vec::new();
    a.try_reserve_exact(n).map_err(|e| e.to_string())?;
    a.resize(n, Acc::default());
    let mut diff = Vec::new();
    diff.try_reserve_exact(n).map_err(|e| e.to_string())?;
    diff.resize(n, Sum::default());
    let cap = budget.min(MAX_WORK);
    let mut work = cap;
    spend(&mut work, mesh.topology_work)?;
    spend(&mut work, pixels + tw * th)?;
    for tri in &mesh.triangles {
        guard::check();
        let b = bounds(&tri.src);
        let (sl, sh) = patch_range(tw, b[0], b[2]);
        let (tl, thigh) = patch_range(th, b[1], b[3]);
        spend(&mut work, (sh - sl) * (thigh - tl))?;
        let mut sp = Poly::new();
        for &p in &tri.src {
            sp.push(V { p, uv: [0.; 2] })?;
        }
        for j in tl..thigh {
            guard::check();
            for i in sl..sh {
                let r = [axis(tw, i), axis(th, j), axis(tw, i + 1), axis(th, j + 1)];
                let source = sp.rect(r, &mut work)?;
                if source.n < 3 {
                    continue;
                }
                let q = map_patch(tri, &source, r)?;
                if q.n < 3 {
                    continue;
                }
                let [xl, yl, xh, yh] = canvas_box(q.b(), w, h);
                // Barycentric mapping may overshoot an exactly integral boundary
                // by an ulp. The actual polygon is contained by the exterior
                // bounds: never index outside its allocated accumulator window.
                let (xl, yl, xh, yh) = (
                    xl.clamp(x0, x1),
                    yl.clamp(y0, y1),
                    xh.clamp(x0, x1),
                    yh.clamp(y0, y1),
                );

                spend(&mut work, (xh - xl) * (yh - yl))?;
                let [u0, u1] = samples(tw, i);
                let [v0, v1] = samples(th, j);
                let ids = [v0 * tw + u0, v0 * tw + u1, v1 * tw + u1, v1 * tw + u0];
                let t = ids.map(|k| &tex[4 * k..4 * k + 4]);
                for y in yl..yh {
                    for x in xl..xh {
                        let cell = q.rect(
                            [x as f64, y as f64, x as f64 + 1., y as f64 + 1.],
                            &mut work,
                        )?;
                        if cell.n < 3 {
                            continue;
                        }
                        let acc = &mut a[(y - y0) * rw + x - x0];
                        for k in 1..cell.n - 1 {
                            spend(&mut work, 12)?;
                            let v = [cell.v[0], cell.v[k], cell.v[k + 1]];
                            let area = 0.5 * orient(v[0].p, v[1].p, v[2].p);
                            if !area.is_finite() || area < -2e-13 {
                                return Err("mesh warp invalid clipped triangle orientation".into());
                            }
                            if area <= 0. {
                                continue;
                            }
                            let q = weights(v, area)?;
                            for i in 0..4 {
                                acc.add(q[i], t[i]);
                            }
                        }
                    }
                }
            }
        }
    }
    coverage(mesh, canvas, &mut diff, &mut work)?;
    Ok(RasterAccum {
        canvas,
        acc: a,
        diff,
        cap,
        work,
    })
}
pub(super) fn raster(
    mesh: &Mesh,
    tw: usize,
    th: usize,
    tex: &[f32],
    w: usize,
    h: usize,
    budget: usize,
) -> Result<ResultFrame, String> {
    let RasterAccum {
        canvas,
        acc: a,
        diff,
        cap,
        mut work,
    } = raster_accumulate(mesh, tw, th, tex, w, h, budget, 16)?;
    let [x0, y0, x1, y1] = canvas;
    let rw = x1 - x0;
    let pixels = w * h;
    let mut out = Vec::new();
    out.try_reserve_exact(pixels * 4)
        .map_err(|e| e.to_string())?;
    out.resize(pixels * 4, 0.);
    let mut max_closure: f64 = 0.;
    let mut total = Sum::default();
    let mut partial = 0;
    let mut full = 0;
    for y in y0..y1 {
        guard::check();
        let mut independent = Sum::default();
        for x in x0..x1 {
            spend(&mut work, 1)?;
            let i = (y - y0) * rw + x - x0;
            independent.add(diff[i].get());
            let cov = independent.get();
            let area = a[i].area.get();
            let err = (cov - area).abs();
            max_closure = max_closure.max(err);
            if !cov.is_finite()
                || !area.is_finite()
                || cov < -AREA_CLOSURE
                || cov > 1. + AREA_CLOSURE
                || area < 0.
                || area > 1. + AREA_CLOSURE
                || err > AREA_CLOSURE
            {
                return Err(format!("mesh warp independent seam/coverage disagreement at ({x},{y}): {area} vs {cov}"));
            }
            total.add(area);
            if area == 0. {
                continue;
            }
            if (area - 1.).abs() <= AREA_CLOSURE {
                full += 1;
            } else {
                partial += 1;
            }
            let scale = area.min(1.) / area;
            let alpha = a[i].alpha.get() * scale;
            if !alpha.is_finite() || alpha < 0. || alpha > area.min(1.) + AREA_CLOSURE {
                return Err("mesh warp integrated alpha exceeds physical coverage".into());
            }
            let k = 4 * (y * w + x);
            let aa = alpha.clamp(0., 1.) as f32;
            for j in 0..3 {
                let c = (a[i].rgb[j].get() * scale) as f32;
                if !c.is_finite() || (aa == 0. && c != 0.) || (aa > 0. && !(c / aa).is_finite()) {
                    return Err("mesh warp associated FLOAT32 output cannot be represented by ordinary verified straight RGBA".into());
                }
                out[k + j] = if aa == 0. { 0. } else { c };
            }
            out[k + 3] = aa;
        }
    }
    Ok(ResultFrame {
        associated: out,
        work: cap - work,
        max_closure,
        visible_area: total.get(),
        partial,
        full,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grid(cols: usize, rows: usize, w: f64, h: f64, x: f64, y: f64) -> Vec<P> {
        (0..rows)
            .flat_map(|j| {
                (0..cols).map(move |i| {
                    [
                        x + i as f64 * w / (cols - 1) as f64,
                        y + j as f64 * h / (rows - 1) as f64,
                    ]
                })
            })
            .collect()
    }
    #[test]
    fn deformed_shared_mesh_has_exact_constant_associated_coverage_and_no_seams() {
        let (w, h) = (9, 7);
        let mut p = grid(3, 3, w as f64, h as f64, 0., 0.);
        p[4] = [5.28, 2.61];
        let m = validate(3, 3, &p, 4, 8, w, h).unwrap();
        for alpha in [1., 0.25] {
            let t = [2., -3., 0.5, alpha];
            let r = raster(&m, 4, 8, &t.repeat(32), w, h, MAX_WORK).unwrap();
            assert_eq!(r.full, w * h);
            assert!(r.max_closure < 1e-12);
            assert!((r.visible_area - (w * h) as f64).abs() < 1e-12);
            for p in r.associated.chunks_exact(4) {
                assert_eq!(p, [2. * alpha, -3. * alpha, 0.5 * alpha, alpha]);
            }
        }
    }
    // Independent integral of separable source sample-center tent, using
    // exact trapezoids over 1D breakpoints. No triangles or output clipping.
    fn tent(n: usize, a: f64, b: f64) -> Vec<f64> {
        let lo = a.max(0.);
        let hi = b.min(n as f64);
        let mut out = vec![0.; n];
        if hi <= lo {
            return out;
        }
        let mut cuts = vec![lo, hi];
        for i in 0..n {
            let v = i as f64 + 0.5;
            if lo < v && v < hi {
                cuts.push(v);
            }
        }
        cuts.sort_by(f64::total_cmp);
        for seg in cuts.windows(2) {
            for &x in seg {
                let z = (x - 0.5).clamp(0., (n - 1) as f64);
                let j = z.floor() as usize;
                let f = z - j as f64;
                out[j] += (seg[1] - seg[0]) * 0.5 * (1. - f);
                out[(j + 1).min(n - 1)] += (seg[1] - seg[0]) * 0.5 * f;
            }
        }
        out
    }
    #[test]
    fn complete_affine_signed_hdr_partial_alpha_and_hidden_rgb_matches_tent_integral() {
        let (tw, th, w, h) = (6, 3, 9, 8);
        let (ox, oy, sx, sy) = (-0.4, 0.25, 8.7, 7.2);
        let tex = (0..tw * th)
            .flat_map(|i| {
                [
                    i as f32 * 0.8 - 1.7,
                    if i % 2 == 0 { 8. } else { -5. },
                    (i % 7) as f32 * 0.7,
                    (i % 5) as f32 * 0.25,
                ]
            })
            .collect::<Vec<_>>();
        let p = grid(5, 4, sx, sy, ox, oy);
        let m = validate(5, 4, &p, tw, th, w, h).unwrap();
        let a = raster(&m, tw, th, &tex, w, h, MAX_WORK).unwrap();
        let mut n = 0;
        let mut max: f64 = 0.;
        for y in 0..h {
            for x in 0..w {
                let wx = tent(
                    tw,
                    (x as f64 - ox) * tw as f64 / sx,
                    (x as f64 + 1. - ox) * tw as f64 / sx,
                );
                let wy = tent(
                    th,
                    (y as f64 - oy) * th as f64 / sy,
                    (y as f64 + 1. - oy) * th as f64 / sy,
                );
                let mut q = [0.; 4];
                for j in 0..th {
                    for i in 0..tw {
                        let z = wx[i] * wy[j] * sx * sy / (tw * th) as f64;
                        let t = &tex[4 * (j * tw + i)..][..4];
                        let alpha = z * f64::from(t[3]);
                        q[3] += alpha;
                        for k in 0..3 {
                            q[k] += alpha * f64::from(t[k]);
                        }
                    }
                }
                for j in 0..4 {
                    let e = (f64::from(a.associated[4 * (y * w + x) + j]) - f64::from(q[j] as f32))
                        .abs();
                    max = max.max(e);
                    n += 1;
                }
            }
        }
        eprintln!(
            "mesh independently integrated complete signed/HDR words {n}, max {max}, seam {}",
            a.max_closure
        );
        assert!(max < 1e-6 && a.max_closure < 1e-12);
        assert!(raster(&m, tw, th, &tex, w, h, 5).is_err());
    }
    #[test]
    fn refuses_folds_nonindexed_contact_and_double_winding_even_with_positive_triangles() {
        let mut p = grid(3, 3, 6., 6., 0., 0.);
        p[4] = [0., 0.];
        assert!(validate(3, 3, &p, 2, 2, 9, 9).is_err());
        p[4] = [-0.3, 0.7];
        assert!(validate(3, 3, &p, 2, 2, 9, 9).is_err());
        let mut q = [[0.; 2]; 9];
        q[4] = [10., 10.];
        // All central triangle orientations positive, but twice-wrapped
        // central fan is not a valid indexed planar embedding.
        for (j, i) in [0, 1, 5, 8, 7, 3].into_iter().enumerate() {
            let a = j as f64 * 2. * std::f64::consts::PI / 3.;
            let r = 3. + j as f64 * 0.4;
            q[i] = [10. + r * a.cos(), 10. + r * a.sin()];
        }
        let a = q[1];
        let b = q[5];
        let d = sub(b, a);
        q[2] = [(a[0] + b[0]) * 0.5 + d[1], (a[1] + b[1]) * 0.5 - d[0]];
        let a = q[3];
        let b = q[7];
        let d = sub(b, a);
        q[6] = [(a[0] + b[0]) * 0.5 - d[1], (a[1] + b[1]) * 0.5 + d[0]];
        for y in 0..2 {
            for x in 0..2 {
                let a = y * 3 + x;
                assert!(
                    orient(q[a], q[a + 1], q[a + 4]) > 0. && orient(q[a], q[a + 4], q[a + 3]) > 0.
                );
            }
        }
        assert!(validate(3, 3, &q, 3, 3, 24, 24)
            .err()
            .unwrap()
            .contains("overlap"));
    }
}

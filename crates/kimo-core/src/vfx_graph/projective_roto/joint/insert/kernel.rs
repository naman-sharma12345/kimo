//! Analytic projected texel-cell area and convex occluder set difference.
//! The visible subpixel geometry is intersected with each source texel
//! before accumulating associated linear RGB/alpha. No multiplication of
//! independently averaged texture and coverage, no bilinear approximation.
use crate::{guard, resource_limits};
pub(super) mod bilinear;
type P = [f64; 2];
const MAX_VERTICES: usize = 64;
const MAX_PIECES: usize = 96;
const MAX_WORK: usize = 80_000_000;
const MAX_TEXELS: usize = 1_048_576;
const MAX_CANVAS: usize = 8_388_608;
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
#[derive(Clone, Copy)]
struct Poly {
    p: [P; MAX_VERTICES],
    n: usize,
}
impl Poly {
    fn empty() -> Self {
        Self {
            p: [[0.; 2]; MAX_VERTICES],
            n: 0,
        }
    }
    fn from(p: &[P]) -> Result<Self, String> {
        let mut x = Self::empty();
        for q in p {
            x.push(*q)?;
        }
        x.close();
        Ok(x)
    }
    fn push(&mut self, q: P) -> Result<(), String> {
        if q.iter().any(|v| !v.is_finite()) {
            return Err("plate insert nonfinite polygon vertex".into());
        }
        if self.n > 0 && self.p[self.n - 1] == q {
            return Ok(());
        }
        if self.n == MAX_VERTICES {
            return Err("plate insert clipped polygon exceeds 64 vertices".into());
        }
        self.p[self.n] = q;
        self.n += 1;
        Ok(())
    }
    fn close(&mut self) {
        if self.n > 1 && self.p[0] == self.p[self.n - 1] {
            self.n -= 1;
        }
    }
    fn slice(&self) -> &[P] {
        &self.p[..self.n]
    }
    fn area(&self) -> Result<f64, String> {
        if self.n < 3 {
            return Ok(0.);
        };
        let mut s = Sum::default();
        let o = self.p[0];
        for i in 1..self.n - 1 {
            s.add(cross(sub(self.p[i], o), sub(self.p[i + 1], o)));
        }
        let a = s.get() * 0.5;
        if !a.is_finite() || a < -1e-12 {
            return Err("plate insert invalid clipped signed area".into());
        }
        Ok(a.max(0.))
    }
    fn bounds(&self) -> [f64; 4] {
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for q in self.slice() {
            b[0] = b[0].min(q[0]);
            b[1] = b[1].min(q[1]);
            b[2] = b[2].max(q[0]);
            b[3] = b[3].max(q[1]);
        }
        b
    }
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn orient(a: P, b: P, p: P) -> f64 {
    cross(sub(b, a), sub(p, a))
}
fn spend(work: &mut usize, n: usize) -> Result<(), String> {
    *work = work
        .checked_sub(n)
        .ok_or("plate insert analytic geometry work budget exceeded")?;
    Ok(())
}
fn overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}
/// A single shared intersection point belongs to both disjoint pieces.
/// Outside pieces are emitted before the inside remainder continues to
/// the next convex edge. Successive holdout differences never double
/// subtract overlapping geometry or rely on area cancellation.
fn split(s: &Poly, a: P, b: P, work: &mut usize) -> Result<(Poly, Poly), String> {
    spend(work, s.n + 1)?;
    let mut inside = Poly::empty();
    let mut outside = Poly::empty();
    if s.n < 3 {
        return Ok((inside, outside));
    }
    for j in 0..s.n {
        let p = s.p[j];
        let q = s.p[(j + 1) % s.n];
        let dp = orient(a, b, p);
        let dq = orient(a, b, q);
        if !dp.is_finite() || !dq.is_finite() {
            return Err("plate insert nonfinite half-plane predicate".into());
        }
        if dp >= 0. {
            inside.push(p)?;
        } else {
            outside.push(p)?;
        }
        if (dp >= 0.) != (dq >= 0.) {
            let f = dp / (dp - dq);
            if !f.is_finite() || !(0. ..=1.).contains(&f) {
                return Err("plate insert unresolved polygon crossing".into());
            }
            let r = [
                (q[0] - p[0]).mul_add(f, p[0]),
                (q[1] - p[1]).mul_add(f, p[1]),
            ];
            inside.push(r)?;
            outside.push(r)?;
        }
    }
    inside.close();
    outside.close();
    Ok((inside, outside))
}
fn clip_cell(mut s: Poly, x: usize, y: usize, work: &mut usize) -> Result<Poly, String> {
    let (x, y) = (x as f64, y as f64);
    let q = [[x, y], [x + 1., y], [x + 1., y + 1.], [x, y + 1.]];
    for j in 0..4 {
        if s.n < 3 {
            break;
        }
        s = split(&s, q[j], q[(j + 1) % 4], work)?.0;
    }
    Ok(s)
}
fn strict_convex(p: &[P]) -> bool {
    p.len() >= 3
        && p.iter().all(|q| q.iter().all(|v| v.is_finite()))
        && (0..p.len()).all(|i| {
            let j = (i + 1) % p.len();
            (0..p.len()).all(|k| k == i || k == j || orient(p[i], p[j], p[k]) > 0.)
        })
}

struct Hold {
    poly: Poly,
    bounds: [f64; 4],
}
fn visible_area(
    cell: Poly,
    holds: &[Hold],
    pieces: &mut Vec<Poly>,
    next: &mut Vec<Poly>,
    work: &mut usize,
) -> Result<f64, String> {
    let original = cell.area()?;
    if original == 0. {
        return Ok(0.);
    }
    pieces.clear();
    next.clear();
    pieces.push(cell);
    for h in holds {
        next.clear();
        for piece in pieces.drain(..) {
            if !overlap(piece.bounds(), h.bounds) {
                if next.len() == MAX_PIECES {
                    return Err("plate insert occluder partition exceeds 96 pieces".into());
                }
                next.push(piece);
                continue;
            }
            let mut remaining = piece;
            for i in 0..h.poly.n {
                if remaining.n < 3 {
                    break;
                }
                let (inside, outside) =
                    split(&remaining, h.poly.p[i], h.poly.p[(i + 1) % h.poly.n], work)?;
                if outside.area()? > 0. {
                    if next.len() == MAX_PIECES {
                        return Err("plate insert occluder partition exceeds 96 pieces".into());
                    }
                    next.push(outside);
                }
                remaining = inside;
            }
        }
        std::mem::swap(pieces, next);
        if pieces.is_empty() {
            return Ok(0.);
        }
    }
    let mut area = Sum::default();
    for p in pieces.iter() {
        area.add(p.area()?);
    }
    let v = area.get();
    if !v.is_finite() || v < -1e-12 || v > original + 1e-10 {
        return Err("plate insert visible area exceeded its exact clipped texel area".into());
    }
    Ok(v.clamp(0., original))
}
#[derive(Clone, Copy, Default)]
struct Acc {
    area: Sum,
    alpha: Sum,
    rgb: [Sum; 3],
}
impl Acc {
    fn add(&mut self, area: f64, rgba: &[f32]) {
        self.area.add(area);
        let weighted = area * f64::from(rgba[3]);
        self.alpha.add(weighted);
        for (a, v) in self.rgb.iter_mut().zip(rgba) {
            a.add(weighted * f64::from(*v));
        }
    }
}
pub(super) struct Raster {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    a: Vec<Acc>,
    pub(super) max_edge: f64,
    pub(super) work: usize,
    pub(super) quadrature: Option<(f64, usize)>,
}
impl Raster {
    pub(super) fn summary(&self) -> Result<(usize, f64, f64), String> {
        let (mut touched, mut area, mut alpha) = (0, Sum::default(), Sum::default());
        for (i, a) in self.a.iter().enumerate() {
            if i % 65536 == 0 {
                guard::check();
            }
            let (x, y) = (a.area.get(), a.alpha.get());
            if !x.is_finite()
                || !y.is_finite()
                || x < -1e-12
                || x > 1. + 1e-9
                || y < -1e-12
                || y > x + 1e-9
            {
                return Err("plate insert accumulated pixel coverage exceeds physical area".into());
            }
            touched += usize::from(y > 0.);
            area.add(x);
            alpha.add(y);
        }
        Ok((touched, area.get(), alpha.get()))
    }
    /// Composite exactly one integrated associated insert over one existing
    /// pixel-constant host backdrop. Leave alpha=0 contributions and all
    /// untouched host words exactly as supplied (including hidden RGB).
    pub(super) fn composite(
        &self,
        host: &mut [f32],
        width: usize,
        height: usize,
    ) -> Result<(), String> {
        if width.checked_mul(height).and_then(|v| v.checked_mul(4)) != Some(host.len())
            || self.x + self.w > width
            || self.y + self.h > height
        {
            return Err("plate insert host raster mismatch".into());
        }
        self.summary()?;
        for (i, a) in self.a.iter().enumerate() {
            if i % 65536 == 0 {
                guard::check();
            }
            let ia = a.alpha.get().clamp(0., 1.);
            if ia == 0. {
                continue;
            }
            let k = 4 * ((self.y + i / self.w) * width + self.x + i % self.w);
            let p = &mut host[k..k + 4];
            let ba = f64::from(p[3]);
            if !(0. ..=1.).contains(&ba) || p[..3].iter().any(|v| !v.is_finite()) {
                return Err(
                    "plate insert requires finite straight working RGB and physical host alpha"
                        .into(),
                );
            }
            let remain = (1. - ia) * ba;
            let out_a = ia + remain;
            for j in 0..3 {
                let v = ((a.rgb[j].get() + remain * f64::from(p[j])) / out_a) as f32;
                if !v.is_finite() {
                    return Err("plate insert working radiance exceeds FLOAT32 bound".into());
                }
                p[j] = v;
            }
            p[3] = out_a as f32;
        }
        Ok(())
    }
}
fn canvas_box(b: [f64; 4], w: usize, h: usize) -> (usize, usize, usize, usize) {
    (
        b[0].floor().clamp(0., w as f64) as usize,
        b[1].floor().clamp(0., h as f64) as usize,
        b[2].ceil().clamp(0., w as f64) as usize,
        b[3].ceil().clamp(0., h as f64) as usize,
    )
}
/// `lattice` shares exactly one projected vertex for every adjacent source
/// texel boundary. Texture samples are piecewise constant over source pixel
/// cells. This is a minification-only analytic box/area filter; no hidden
/// bilinear upsampling. The maximum projected cell edge is checked for
/// every texel, including offscreen cells.
pub(super) fn raster(
    w: usize,
    h: usize,
    tw: usize,
    th: usize,
    lattice: &[P],
    texture: &[f32],
    holdouts: &[Vec<P>],
) -> Result<Raster, String> {
    let n = w
        .checked_mul(h)
        .filter(|n| *n <= MAX_CANVAS && *n as u64 <= resource_limits::current().max_pixels)
        .ok_or("plate insert canvas budget exceeded")?;
    if n == 0
        || !(1..=3).contains(&holdouts.len())
        || tw == 0
        || th == 0
        || tw
            .checked_mul(th)
            .filter(|n| *n <= MAX_TEXELS)
            .and_then(|v| v.checked_mul(4))
            != Some(texture.len())
        || tw
            .checked_add(1)
            .and_then(|v| th.checked_add(1).and_then(|h| v.checked_mul(h)))
            != Some(lattice.len())
    {
        return Err(
            "plate insert needs bounded texture/lattice/canvas and 1..3 convex holdouts".into(),
        );
    }
    let extent = 16. * w.max(h) as f64;
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for q in lattice {
        if q.iter().any(|v| !v.is_finite() || v.abs() > extent) {
            return Err("plate insert projected footprint outside bounded native chart".into());
        }
        b[0] = b[0].min(q[0]);
        b[1] = b[1].min(q[1]);
        b[2] = b[2].max(q[0]);
        b[3] = b[3].max(q[1]);
    }
    let (x0, y0, x1, y1) = canvas_box(b, w, h);
    let (rw, rh) = (x1 - x0, y1 - y0);
    let count = rw
        .checked_mul(rh)
        .ok_or("plate insert workspace overflow")?;
    resource_limits::reserve(
        count
            .checked_mul(std::mem::size_of::<Acc>())
            .and_then(|v| v.checked_add(2 * MAX_PIECES * std::mem::size_of::<Poly>()))
            .ok_or("plate insert workspace overflow")?,
    )?;
    let mut a = Vec::new();
    a.try_reserve_exact(count).map_err(|e| e.to_string())?;
    a.resize(count, Acc::default());
    let mut holds = Vec::new();
    for h in holdouts {
        if !(3..=16).contains(&h.len())
            || !strict_convex(h)
            || h.iter().flatten().any(|v| v.abs() > extent)
        {
            return Err("plate insert holdouts must be bounded positive convex straight paths (3..16 vertices)".into());
        }
        let poly = Poly::from(h)?;
        holds.push(Hold {
            bounds: poly.bounds(),
            poly,
        });
    }
    let mut pieces = Vec::new();
    let mut next = Vec::new();
    pieces
        .try_reserve_exact(MAX_PIECES)
        .map_err(|e| e.to_string())?;
    next.try_reserve_exact(MAX_PIECES)
        .map_err(|e| e.to_string())?;
    let mut work = MAX_WORK;
    let mut max_edge: f64 = 0.;
    let stride = tw + 1;
    for ty in 0..th {
        guard::check();
        for tx in 0..tw {
            spend(&mut work, 1)?;
            let k = ty * stride + tx;
            let q = [
                lattice[k],
                lattice[k + 1],
                lattice[k + stride + 1],
                lattice[k + stride],
            ];
            if !strict_convex(&q) {
                return Err(
                    "plate insert projected texel folds or is numerically degenerate".into(),
                );
            }
            for j in 0..4 {
                let d = sub(q[(j + 1) % 4], q[j]);
                let edge = d[0].hypot(d[1]);
                max_edge = max_edge.max(edge);
                if edge > 1. + 1e-10 {
                    return Err("plate insert requires minification-only area profile, projected texel edge exceeds one pixel".into());
                }
            }
            let tex = &texture[4 * (ty * tw + tx)..4 * (ty * tw + tx) + 4];
            if tex.iter().any(|v| !v.is_finite()) || !(0. ..=1.).contains(&tex[3]) {
                return Err(
                    "plate insert texture requires finite straight FLOAT RGB and physical alpha"
                        .into(),
                );
            }
            let poly = Poly::from(&q)?;
            let (xl, yl, xh, yh) = canvas_box(poly.bounds(), w, h);
            if (xh - xl) * (yh - yl) > 9 {
                return Err("plate insert texel pixel-footprint budget exceeded".into());
            }
            for y in yl..yh {
                for x in xl..xh {
                    let cell = clip_cell(poly, x, y, &mut work)?;
                    let vis = visible_area(cell, &holds, &mut pieces, &mut next, &mut work)?;
                    if vis > 0. {
                        a[(y - y0) * rw + x - x0].add(vis, tex);
                    }
                }
            }
        }
    }
    let r = Raster {
        x: x0,
        y: y0,
        w: rw,
        h: rh,
        a,
        max_edge,
        work: MAX_WORK - work,
        quadrature: None,
    };
    r.summary()?;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<P> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    fn grid(tw: usize, th: usize, x: f64, y: f64, sx: f64, sy: f64) -> Vec<P> {
        (0..=th)
            .flat_map(|j| (0..=tw).map(move |i| [x + i as f64 * sx, y + j as f64 * sy]))
            .collect()
    }
    #[test]
    fn disjoint_texture_and_holdout_are_not_product_of_pixel_averages() {
        let lattice = grid(2, 1, 0., 0., 0.5, 1.);
        let texture = [1., 0., 0., 1., 0., 0., 1., 1.];
        let r = raster(1, 1, 2, 1, &lattice, &texture, &[rect(0.5, 0., 0.5, 1.)]).unwrap();
        let mut host = [0., 0., 0., 1.];
        r.composite(&mut host, 1, 1).unwrap();
        // Actual left red half is visible; old averaged texture times
        // averaged matte would wrongly introduce 0.25 blue into this pixel.
        assert_eq!(host, [0.5, 0., 0., 1.]);
        assert_eq!(r.summary().unwrap(), (1, 0.5, 0.5));
        let r = raster(
            1,
            1,
            1,
            1,
            &grid(1, 1, 0., 0., 1., 1.),
            &[2., -1., 0.5, 0.5],
            &[rect(0., 0., 0.5, 1.), rect(0.25, 0., 0.5, 1.)],
        )
        .unwrap();
        let mut host = [0.4, 0.2, 0.6, 0.5];
        r.composite(&mut host, 1, 1).unwrap();
        // Visible quarter coverage; texture alpha .5 => insert alpha .125;
        // backdrop alpha .5 contributes .4375, not straight-RGB interpolation.
        let ia = 0.125;
        let ba = 0.4375;
        for (j, v) in [2., -1., 0.5].iter().enumerate() {
            let original = [0.4f32, 0.2, 0.6][j] as f64;
            assert!((host[j] as f64 - (ia * v + ba * original) / (ia + ba)).abs() < 1e-7);
        }
        assert_eq!(host[3], 0.5625);
    }
    fn intersection(rects: &[[f64; 4]]) -> f64 {
        let mut r = [
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::INFINITY,
        ];
        for p in rects {
            r[0] = r[0].max(p[0]);
            r[1] = r[1].max(p[1]);
            r[2] = r[2].min(p[2]);
            r[3] = r[3].min(p[3]);
        }
        (r[2] - r[0]).max(0.) * (r[3] - r[1]).max(0.)
    }
    #[test]
    fn independent_rectangle_intersection_oracle_all_pixels_signed_alpha_overlap() {
        let (w, h, tw, th) = (9, 7, 13, 11);
        let tex = (0..tw * th)
            .flat_map(|i| {
                [
                    (i % 11) as f32 * 0.21 - 0.7,
                    (i % 9) as f32 * 0.4,
                    (i % 7) as f32 * 0.3 - 0.5,
                    (i % 5) as f32 * 0.25,
                ]
            })
            .collect::<Vec<_>>();
        let mut tested = 0;
        let mut worst: f64 = 0.;
        for i in 0..40 {
            let x = -1.2 + (i as f64 * 0.39).sin() * 1.4;
            let y = -0.2 + (i as f64 * 0.49).cos() * 0.7;
            let sx = 0.43 + (i as f64 * 0.41).sin() * 0.19;
            let sy = 0.58 + (i as f64 * 0.27).cos() * 0.17;
            let hold = [
                [1.13, 0.37, 3.27, 3.9],
                [2.2, 2.1, 5.4, 4.71],
                [4.1, 1.5, 6.3, 2.8],
            ];
            let hpoly = hold
                .iter()
                .map(|p| rect(p[0], p[1], p[2] - p[0], p[3] - p[1]))
                .collect::<Vec<_>>();
            let r = raster(w, h, tw, th, &grid(tw, th, x, y, sx, sy), &tex, &hpoly).unwrap();
            let original = [0.15f32, 0.47, 0.3, 0.75];
            let mut host = vec![0.; w * h * 4];
            for p in host.chunks_exact_mut(4) {
                p.copy_from_slice(&original);
            }
            r.composite(&mut host, w, h).unwrap();
            for py in 0..h {
                for px in 0..w {
                    let pixel = [px as f64, py as f64, px as f64 + 1., py as f64 + 1.];
                    let mut a = 0.;
                    let mut rgb = [0.; 3];
                    for ty in 0..th {
                        for tx in 0..tw {
                            let cell = [
                                x + tx as f64 * sx,
                                y + ty as f64 * sy,
                                x + (tx + 1) as f64 * sx,
                                y + (ty + 1) as f64 * sy,
                            ];
                            let base = intersection(&[pixel, cell]);
                            let mut visible = base;
                            for mask in 1usize..8 {
                                let mut rs = vec![pixel, cell];
                                for j in 0..3 {
                                    if mask & (1 << j) != 0 {
                                        rs.push(hold[j]);
                                    }
                                }
                                let o = intersection(&rs);
                                visible += if mask.count_ones() % 2 == 1 { -o } else { o };
                            }
                            let weight = visible.max(0.) * tex[(ty * tw + tx) * 4 + 3] as f64;
                            a += weight;
                            for j in 0..3 {
                                rgb[j] += weight * tex[(ty * tw + tx) * 4 + j] as f64;
                            }
                        }
                    }
                    let ba = (1. - a) * original[3] as f64;
                    let oa = a + ba;
                    for j in 0..3 {
                        let expected = ((rgb[j] + ba * original[j] as f64) / oa) as f32;
                        worst =
                            worst.max((host[(py * w + px) * 4 + j] as f64 - expected as f64).abs());
                    }
                    worst =
                        worst.max((host[(py * w + px) * 4 + 3] as f64 - oa as f32 as f64).abs());
                    tested += 4;
                }
            }
        }
        assert!(
            worst < 2e-7,
            "{tested} independent output words, max {worst}"
        );
        println!("{tested} independent output words, max {worst}");
    }
    #[test]
    fn refuses_magnification_nonphysical_alpha_or_nonconvex_holdout() {
        let lattice = grid(1, 1, 0., 0., 1.5, 0.5);
        assert!(raster(
            2,
            2,
            1,
            1,
            &lattice,
            &[1., 1., 1., 1.],
            &[rect(0., 0., 0.2, 0.2)]
        )
        .err()
        .unwrap()
        .contains("minification-only"));
        assert!(raster(
            1,
            1,
            1,
            1,
            &grid(1, 1, 0., 0., 1., 1.),
            &[1., 1., 1., 1.1],
            &[rect(0., 0., 0.2, 0.2)]
        )
        .is_err());
        assert!(raster(
            1,
            1,
            1,
            1,
            &grid(1, 1, 0., 0., 1., 1.),
            &[1., 1., 1., 1.],
            &[vec![[0., 0.], [1., 0.], [0.5, 0.5], [1., 1.], [0., 1.]]]
        )
        .is_err());
    }
}

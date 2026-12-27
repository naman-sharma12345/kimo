//! Exact common-pixel hard Boolean area of bounded flattened polygons.
//! Each group contains certified disjoint simple islands/holes, with parity
//! membership. Cross-group intersections are allowed. Never compose averaged
//! alpha masks. Split each horizontal row at every edge endpoint and actual
//! ordering crossing, then analytically integrate pixel-clipped intervals.
use crate::{guard, resource_limits};
type Point = [f64; 2];
const MAX_EDGES: usize = 32768;
const MAX_FRAGMENTS: usize = 1_000_000;
const MAX_ROW_FRAGMENTS: usize = 2048;
const MAX_PAIR_TESTS: usize = 8_000_000;
const MAX_SWEEP_WORK: usize = 40_000_000;
const MAX_PIXELS: usize = 8_388_608;
#[derive(Clone, Copy, Debug)]
struct Fragment {
    group: usize,
    lo: f64,
    hi: f64,
    xlo: f64,
    xhi: f64,
}
impl Fragment {
    fn x(self, y: f64) -> f64 {
        if y == self.lo {
            self.xlo
        } else if y == self.hi {
            self.xhi
        } else {
            self.xlo + (self.xhi - self.xlo) * ((y - self.lo) / (self.hi - self.lo))
        }
    }
}
fn spend(budget: &mut usize, n: usize, label: &str) -> Result<(), String> {
    *budget = budget
        .checked_sub(n)
        .ok_or_else(|| format!("multi-plane roto {label} budget exceeded"))?;
    Ok(())
}
// Analytic mean of clamp(linear(a,b),0,1). Use interval length plus
// trapezoid inside 0..1, not nearly equal huge antiderivatives.
fn clipped_average(a: f64, b: f64) -> f64 {
    let lo = a.min(b);
    let hi = a.max(b);
    if hi <= 0. {
        return 0.;
    }
    if lo >= 1. {
        return 1.;
    }
    if hi == lo {
        return lo.clamp(0., 1.);
    }
    if lo >= 0. && hi <= 1. {
        return (lo + hi) * 0.5;
    }
    let span = hi - lo;
    let u = lo.clamp(0., 1.);
    let v = hi.clamp(0., 1.);
    let ramp = (v - u) / span * (u + v) * 0.5;
    let one = if hi > 1. { (hi - 1.) / span } else { 0. };
    ramp + one
}
fn row_range(y0: f64, y1: f64, h: usize) -> (usize, usize) {
    (
        y0.floor().clamp(0., h as f64) as usize,
        y1.ceil().clamp(0., h as f64) as usize,
    )
}
fn tol(coords: &[f64]) -> f64 {
    64. * f64::EPSILON * coords.iter().map(|x| x.abs()).fold(1., f64::max)
}
/// Calculate true crossing ordinates of two row-clipped affine edges. Exact
/// coincident lines and shared endpoints are not ordering crossings.
#[derive(Clone, Copy)]
struct Crossing {
    y: f64,
    x: f64,
    a: usize,
    b: usize,
}
fn crossings(
    a: Fragment,
    b: Fragment,
    ai: usize,
    bi: usize,
    hits: &mut Vec<Crossing>,
) -> Result<(), String> {
    let l = a.lo.max(b.lo);
    let h = a.hi.min(b.hi);
    if h <= l {
        return Ok(());
    }
    let (al, ah, bl, bh) = (a.x(l), a.x(h), b.x(l), b.x(h));
    let dl = al - bl;
    let dh = ah - bh;
    if !dl.is_finite() || !dh.is_finite() {
        return Err("multi-plane roto nonfinite edge intersection".into());
    }
    if dl != 0. && dh != 0. && dl.signum() != dh.signum() {
        let u = dl.abs() / (dl.abs() + dh.abs());
        let y = l + (h - l) * u;
        // Crossing at a shared f64 endpoint genuinely has no interior
        // representable ordinate. Refuse rather than silently changing
        // ordering in a numerically unresolvable interior slab.
        if !(y > l && y < h) {
            return Err(
                "multi-plane roto unresolvable edge-order crossing at numerical endpoint".into(),
            );
        }
        // y is rounded to one representable row ordinate. Re-evaluating a
        // nearly horizontal edge at that rounded ordinate needlessly
        // magnifies the rounding by its very large dx/dy. Preserve the
        // pair identity and evaluate the common x by interpolation on the
        // better-conditioned edge (smaller x change on this overlap).
        let x = if (ah - al).abs() <= (bh - bl).abs() {
            (ah - al).mul_add(u, al)
        } else {
            (bh - bl).mul_add(u, bl)
        };
        if !x.is_finite() {
            return Err("multi-plane roto nonfinite crossing coordinate".into());
        }
        hits.push(Crossing { y, x, a: ai, b: bi });
    }
    Ok(())
}
#[derive(Clone, Copy)]
struct Boundary {
    group: usize,
    left: f64,
    right: f64,
    center: f64,
}
fn add_interval(
    row: &mut [f64],
    l: Boundary,
    r: Boundary,
    dt: f64,
    work: &mut usize,
) -> Result<(), String> {
    let error = tol(&[l.left, l.right, r.left, r.right]);
    if l.left > r.left + error || l.right > r.right + error {
        return Err(
            "multi-plane roto edge order changed inside a supposedly common Boolean slab".into(),
        );
    }
    let w = row.len();
    let x0 = l
        .left
        .min(l.right)
        .min(r.left.min(r.right))
        .floor()
        .clamp(0., w as f64) as usize;
    let x1 = l
        .left
        .max(l.right)
        .max(r.left.max(r.right))
        .ceil()
        .clamp(0., w as f64) as usize;
    spend(work, 1 + x1 - x0, "analytic interval")?;
    for x in x0..x1 {
        let right = x as f64 + 1.;
        let a = clipped_average(right - l.left, right - l.right);
        let b = clipped_average(right - r.left, right - r.right);
        let d = a - b;
        // Only round-off closure, not a geometric clipping approximation.
        // Affine order was explicitly checked at both slab endpoints.
        if !d.is_finite() || d < -error || d > 1. + error {
            return Err("multi-plane roto invalid analytic interval coverage".into());
        }
        row[x] += dt * d.clamp(0., 1.);
    }
    Ok(())
}
fn row(
    fragments: &[Fragment],
    coverage: &mut [f64],
    truth: u16,
    pair_budget: &mut usize,
    work: &mut usize,
) -> Result<(), String> {
    if fragments.is_empty() {
        return Ok(());
    }
    let n = fragments.len();
    if n > MAX_ROW_FRAGMENTS {
        return Err("multi-plane roto active row exceeds 2048 edges".into());
    }
    let pair_count = n
        .checked_mul(n - 1)
        .ok_or("multi-plane roto crossing count overflow")?
        / 2;
    spend(pair_budget, pair_count, "pair intersection")?;
    // Bound actual crossing-event allocation, not merely the edge count.
    // 2048 simultaneous edges could otherwise imply ~2 million events.
    resource_limits::reserve(
        (2 * n + pair_count + 2)
            .checked_mul(8)
            .ok_or("multi-plane roto row event bytes overflow")?,
    )?;
    resource_limits::reserve(
        pair_count
            .checked_mul(std::mem::size_of::<Crossing>())
            .ok_or("multi-plane roto crossing bytes overflow")?,
    )?;
    let mut hits = Vec::new();
    hits.try_reserve_exact(pair_count)
        .map_err(|e| format!("multi-plane roto crossing allocation: {e}"))?;
    let mut events = Vec::new();
    events
        .try_reserve_exact(2 * n + pair_count + 2)
        .map_err(|e| format!("multi-plane roto row-event allocation: {e}"))?;
    events.extend([0., 1.]);
    for f in fragments {
        events.extend([f.lo, f.hi]);
    }
    for (i, a) in fragments.iter().enumerate() {
        if i % 64 == 0 {
            guard::check();
        }
        for (j, b) in fragments[..i].iter().enumerate() {
            if a.group != b.group {
                crossings(*a, *b, i, j, &mut hits)?;
            }
        }
    }
    hits.sort_by(|a, b| a.y.total_cmp(&b.y));
    events.extend(hits.iter().map(|q| q.y));
    events.sort_by(f64::total_cmp);
    events.dedup_by(|a, b| *a == *b);
    let mut boundaries = Vec::new();
    boundaries
        .try_reserve_exact(n)
        .map_err(|e| format!("multi-plane roto slab allocation: {e}"))?;
    let mut left = vec![None; n];
    let mut right = vec![None; n];
    // Absolute per-row upper bound on integral perturbation introduced by
    // rounding representable intersection ordinates and enforcing their
    // common-x identity. This is far below one FLOAT coverage ulp at 1.
    // A genuinely unresolvable event cluster still refuses; this is NOT a
    // global edge-order or geometry tolerance.
    let mut roundoff_area = 0.;
    let snap = |y, values: &mut [Option<f64>], work: &mut usize| -> Result<(), String> {
        values.fill(None);
        let start = hits.partition_point(|q| q.y < y);
        let end = hits.partition_point(|q| q.y <= y);
        spend(work, n + 2 * (end - start), "crossing identity")?;
        for q in &hits[start..end] {
            for i in [q.a, q.b] {
                if let Some(v) = values[i] {
                    if (q.x - v).abs() > tol(&[q.x, v]) {
                        return Err(
                            "multi-plane roto unresolved coincident crossing cluster".into()
                        );
                    }
                } else {
                    values[i] = Some(q.x);
                }
            }
        }
        Ok(())
    };
    for (k, s) in events.windows(2).enumerate() {
        if k % 256 == 0 {
            guard::check();
        }
        let (l, h) = (s[0], s[1]);
        let dt = h - l;
        if dt <= 0. {
            continue;
        }
        let mid = l + dt * 0.5;
        // A mathematically positive slab narrower than the representable
        // ordinate can occur with near-coincident intersections. Fail
        // closed instead of guessing geometry in that slab.
        if !(mid > l && mid < h) {
            return Err("multi-plane roto unresolvable sub-ULP Boolean slab".into());
        }
        spend(work, n + 1, "slab evaluation")?;
        boundaries.clear();
        snap(l, &mut left, work)?;
        snap(h, &mut right, work)?;
        for (i, f) in fragments
            .iter()
            .enumerate()
            .filter(|(_, f)| mid >= f.lo && mid < f.hi)
        {
            // Both endpoints must be inside this active fragment; all
            // fragment endpoints were included in the event partition.
            if l < f.lo || h > f.hi {
                return Err("multi-plane roto inconsistent active edge slab".into());
            }
            let (xl, xr) = (f.x(l), f.x(h));
            let (sl, sr) = (left[i].unwrap_or(xl), right[i].unwrap_or(xr));
            // For any clipped cell, moving one affine boundary changes
            // integrated area at most the integral of its absolute x
            // movement, bounded by this endpoint trapezoid. Include a
            // conservative y-ordinate rounding charge when a crossing is
            // present. Never accept a large correction simply because the
            // edge has a large slope.
            roundoff_area += 0.5 * dt * ((sl - xl).abs() + (sr - xr).abs())
                + f64::EPSILON * 4. * f64::from(left[i].is_some() as u8 + right[i].is_some() as u8);
            if !roundoff_area.is_finite() || roundoff_area > 1e-9 {
                return Err(
                    "multi-plane roto crossing roundoff exceeds certified cell-area bound".into(),
                );
            }
            let b = Boundary {
                group: f.group,
                left: sl,
                right: sr,
                center: sl * 0.5 + sr * 0.5,
            };
            if [b.left, b.right, b.center].iter().any(|v| !v.is_finite()) {
                return Err("multi-plane roto nonfinite slab edge".into());
            }
            boundaries.push(b);
        }
        boundaries.sort_by(|a, b| {
            a.center
                .total_cmp(&b.center)
                .then(a.left.total_cmp(&b.left))
                .then(a.right.total_cmp(&b.right))
                .then(a.group.cmp(&b.group))
        });
        let mut state = 0usize;
        let mut previous: Option<Boundary> = None;
        for b in boundaries.iter().copied() {
            if let Some(a) = previous {
                let epsilon = tol(&[a.left, a.right, b.left, b.right]);
                if a.left > b.left + epsilon || a.right > b.right + epsilon {
                    return Err("multi-plane roto unresolved across-plane edge ordering".into());
                }
                if a.center == b.center && (a.left - b.left).abs() > (epsilon)
                    || (a.center == b.center && (a.right - b.right).abs() > epsilon)
                {
                    return Err("multi-plane roto ambiguous coincident boundary order".into());
                }
                if truth & (1u16 << state) != 0 {
                    add_interval(coverage, a, b, dt, work)?;
                }
            }
            // Coincident edges naturally contribute zero-width intervals;
            // toggling all coincident roles before the next nonzero interval
            // realizes exact Boolean geometry even for identical contours.
            state ^= 1usize << b.group;
            previous = Some(b);
        }
        if state != 0 {
            return Err("multi-plane roto unclosed group parity in row sweep".into());
        }
    }
    for x in coverage {
        if !x.is_finite() || *x < -1e-8 || *x > 1. + 1e-8 {
            return Err("multi-plane roto analytic cell area outside physical coverage".into());
        }
        *x = x.clamp(0., 1.);
    }
    Ok(())
}
/// Group geometry consists of disjoint certified contours (parity encodes
/// their holes). truth is a 16-bit LUT for ≤4 groups. Bit zero must be off;
/// bounded Boolean expressions can never select the infinite exterior.
pub(super) fn raster(
    groups: &[Vec<Vec<Point>>],
    truth: u16,
    w: usize,
    h: usize,
) -> Result<Vec<f64>, String> {
    if !(2..=4).contains(&groups.len()) || truth & 1 != 0 || w == 0 || h == 0 {
        return Err(
            "multi-plane roto needs bounded groups, Boolean expression and nonempty raster".into(),
        );
    }
    let n = w
        .checked_mul(h)
        .filter(|&n| n <= MAX_PIXELS && n as u64 <= resource_limits::current().max_pixels)
        .ok_or("multi-plane roto raster exceeds pixel bound")?;
    let edges = groups
        .iter()
        .flat_map(|g| g.iter())
        .map(Vec::len)
        .sum::<usize>();
    if edges > MAX_EDGES
        || groups
            .iter()
            .any(|g| g.is_empty() || g.iter().any(|p| p.len() < 3))
    {
        return Err(
            "multi-plane roto joint flattened polygon exceeds 32768 edges or has empty groups"
                .into(),
        );
    }
    // Count row fragments before allocating any large per-row storage.
    let mut counts = vec![0usize; h];
    let mut total = 0usize;
    for g in groups {
        for p in g {
            for i in 0..p.len() {
                let a = p[i];
                let b = p[(i + 1) % p.len()];
                if a.iter().chain(b.iter()).any(|v| !v.is_finite()) {
                    return Err("multi-plane roto nonfinite polygon vertex".into());
                }
                let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
                if y1 <= y0 {
                    continue;
                }
                let (yl, yh) = row_range(y0, y1, h);
                total = total
                    .checked_add(yh - yl)
                    .filter(|v| *v <= MAX_FRAGMENTS)
                    .ok_or("multi-plane roto total row-fragment budget exceeds 1000000")?;
                for y in yl..yh {
                    counts[y] += 1;
                    if counts[y] > MAX_ROW_FRAGMENTS {
                        return Err("multi-plane roto active row exceeds 2048 edges".into());
                    }
                }
            }
        }
    }
    resource_limits::reserve(
        total
            .checked_mul(std::mem::size_of::<Fragment>())
            .and_then(|b| b.checked_add(n.checked_mul(8)?))
            .and_then(|b| b.checked_add(h.checked_mul(std::mem::size_of::<Vec<Fragment>>())?))
            .ok_or("multi-plane roto workspace overflow")?,
    )?;
    let mut rows = Vec::with_capacity(h);
    for count in counts {
        let mut r = Vec::new();
        r.try_reserve_exact(count)
            .map_err(|e| format!("multi-plane roto edge fragment allocation: {e}"))?;
        rows.push(r);
    }
    for (group, g) in groups.iter().enumerate() {
        for p in g {
            for i in 0..p.len() {
                guard::check();
                let mut a = p[i];
                let mut b = p[(i + 1) % p.len()];
                if a[1] == b[1] {
                    continue;
                }
                if a[1] > b[1] {
                    std::mem::swap(&mut a, &mut b);
                }
                let (yl, yh) = row_range(a[1], b[1], h);
                let dy = b[1] - a[1];
                let dx = b[0] - a[0];
                for y in yl..yh {
                    let yy = y as f64;
                    let lo = yy.max(a[1]);
                    let hi = (yy + 1.).min(b[1]);
                    if hi <= lo {
                        continue;
                    }
                    let xlo = if lo == a[1] {
                        a[0]
                    } else if lo == b[1] {
                        b[0]
                    } else {
                        a[0] + dx * ((lo - a[1]) / dy)
                    };
                    let xhi = if hi == a[1] {
                        a[0]
                    } else if hi == b[1] {
                        b[0]
                    } else {
                        a[0] + dx * ((hi - a[1]) / dy)
                    };
                    if !xlo.is_finite() || !xhi.is_finite() {
                        return Err("multi-plane roto nonfinite row edge clip".into());
                    }
                    rows[y].push(Fragment {
                        group,
                        lo: lo - yy,
                        hi: hi - yy,
                        xlo,
                        xhi,
                    });
                }
            }
        }
    }
    let mut result = Vec::new();
    result
        .try_reserve_exact(n)
        .map_err(|e| format!("multi-plane roto coverage allocation: {e}"))?;
    result.resize(n, 0.);
    let mut pair_budget = MAX_PAIR_TESTS;
    let mut work = MAX_SWEEP_WORK;
    for (y, fragments) in rows.iter().enumerate() {
        guard::check();
        row(
            fragments,
            &mut result[y * w..(y + 1) * w],
            truth,
            &mut pair_budget,
            &mut work,
        )?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    fn cross(a: Point, b: Point, p: Point) -> f64 {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    }
    // Independent convex clipping + shoelace area, not the production row
    // partition/interval integral. Tests arbitrary offscreen crossings.
    fn clip(p: &[Point], q: &[Point]) -> Vec<Point> {
        let mut a = p.to_vec();
        for j in 0..q.len() {
            if a.is_empty() {
                break;
            }
            let u = q[j];
            let v = q[(j + 1) % q.len()];
            let mut out = Vec::new();
            for k in 0..a.len() {
                let x = a[k];
                let y = a[(k + 1) % a.len()];
                let dx = cross(u, v, x);
                let dy = cross(u, v, y);
                if dx >= 0. {
                    out.push(x);
                }
                if (dx >= 0.) != (dy >= 0.) {
                    let t = dx / (dx - dy);
                    out.push([x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t]);
                }
            }
            a = out;
        }
        a
    }
    fn area(p: &[Point]) -> f64 {
        if p.len() < 3 {
            return 0.;
        }
        p.iter()
            .enumerate()
            .map(|(i, a)| {
                let b = p[(i + 1) % p.len()];
                a[0] * b[1] - a[1] * b[0]
            })
            .sum::<f64>()
            .abs()
            * 0.5
    }
    #[test]
    fn coincident_and_complementary_subpixel_sets_are_not_raster_alpha_math() {
        let left = rect(0., 0., 0.5, 1.);
        let right = rect(0.5, 0., 0.5, 1.);
        let duplicate = vec![vec![left.clone()], vec![left.clone()]];
        let complementary = vec![vec![left], vec![right]];
        for (g, expected) in [
            (duplicate, [0.5, 0.5, 0., 0.]),
            (complementary, [1., 0., 0.5, 1.]),
        ] {
            for (t, v) in [
                (0b1110, expected[0]),
                (0b1000, expected[1]),
                (0b0010, expected[2]),
                (0b0110, expected[3]),
            ] {
                let a = raster(&g, t, 1, 1).unwrap();
                assert_eq!(a, [v]);
            }
        }
        let hole = vec![
            vec![rect(0., 0., 3., 3.), rect(0.5, 0.5, 2., 2.)],
            vec![rect(1., 1., 1., 1.)],
        ];
        let a = raster(&hole, 0b1110, 3, 3).unwrap();
        let b = raster(&hole, 0b1000, 3, 3).unwrap();
        assert_eq!(a, [0.75, 0.5, 0.75, 0.5, 1., 0.5, 0.75, 0.5, 0.75]);
        assert_eq!(b, [0.; 9]);
    }
    #[test]
    fn actual_stock_nearly_horizontal_crossing_keeps_common_endpoint() {
        // Independently measured frame-1 projective quads from the CC0
        // two-plane stock fixture. Foreground's top edge changes x by
        // ~79px over only 0.0003924px y. Re-evaluating the rounded y
        // intersection on both edges used to falsely refuse a real frame.
        let a = vec![
            [46.24978099907176, 30.499467515282355],
            [168.7500702984119, 30.499520159808565],
            [168.75001412306437, 152.25006516878148],
            [46.25002049285282, 152.25009572065022],
        ];
        let b = vec![
            [135.24980325539264, 58.75057158809106],
            [214.49873066219803, 58.75096399010726],
            [214.4999271590381, 133.50004439374896],
            [135.2501123873736, 133.50011865264082],
        ];
        let g = vec![vec![a.clone()], vec![b.clone()]];
        let mut worst: f64 = 0.;
        for (truth, op) in [(0b1110, 0), (0b1000, 1), (0b0010, 2), (0b0110, 3)] {
            let actual = raster(&g, truth, 320, 180).unwrap();
            for y in 0..180 {
                for x in 0..320 {
                    let cell = rect(x as f64, y as f64, 1., 1.);
                    let pa = clip(&a, &cell);
                    let pb = clip(&b, &cell);
                    let u = area(&pa);
                    let v = area(&pb);
                    let i = area(&clip(&pa, &b));
                    let expected = match op {
                        0 => u + v - i,
                        1 => i,
                        2 => u - i,
                        _ => u + v - 2. * i,
                    };
                    worst = worst.max((actual[y * 320 + x] - expected).abs());
                }
            }
        }
        assert!(worst < 2e-10, "actual stock near-horizontal max {worst}");
        println!("230400 independently clipped actual-stock near-horizontal cell comparisons: max {worst:0.12e}");
    }
    #[test]
    fn independently_clipped_crossing_geometry_all_four_boolean_ops() {
        let mut worst: f64 = 0.;
        let mut tested = 0;
        for k in 0..80 {
            let k = k as f64;
            let a = rect(
                -2. + (k * 0.23).sin() * 3.,
                -1. + (k * 0.71).cos() * 2.,
                9.25,
                7.75,
            );
            let angle = 0.1 + k * 0.053;
            let (s, c) = angle.sin_cos();
            let b = rect(-4., -3., 8., 6.)
                .into_iter()
                .map(|p| {
                    [
                        c * p[0] - s * p[1] + 5. + (k * 0.39).sin() * 3.,
                        s * p[0] + c * p[1] + 4. + (k * 0.17).cos() * 2.,
                    ]
                })
                .collect::<Vec<_>>();
            let g = vec![vec![a.clone()], vec![b.clone()]];
            for (t, op) in [(0b1110, 0), (0b1000, 1), (0b0010, 2), (0b0110, 3)] {
                let actual = raster(&g, t, 11, 9).unwrap_or_else(|e| panic!("k {k} op {op}: {e}"));
                for y in 0..9 {
                    for x in 0..11 {
                        let boxp = rect(x as f64, y as f64, 1., 1.);
                        let pa = clip(&a, &boxp);
                        let pb = clip(&b, &boxp);
                        let i = area(&clip(&pa, &b));
                        let u = area(&pa);
                        let v = area(&pb);
                        let expected = match op {
                            0 => u + v - i,
                            1 => i,
                            2 => u - i,
                            _ => u + v - 2. * i,
                        };
                        worst = worst.max((actual[y * 11 + x] - expected).abs());
                        tested += 1;
                    }
                }
            }
        }
        assert!(worst < 2e-10, "max {worst}");
        println!("{tested} independent exact convex clipped cell comparisons: max {worst:0.12e}");
    }
}

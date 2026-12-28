//! Rational-projective curves and analytic signed area of a simple closed
//! flattened contour. Different from applying H to Cartesian controls and
//! pretending the result is another ordinary cubic.
use super::{Point, Quad};

pub(super) const MAX_VERTICES: usize = 32768;
const MAX_EDGE_WORK: usize = 20_000_000;
const MAX_INTERSECTION_CHECKS: usize = 8_000_000;
type HPoint = [f64; 3];

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn orient(a: Point, b: Point, c: Point) -> f64 {
    cross(sub(b, a), sub(c, a))
}
fn len(a: Point) -> f64 {
    a[0].hypot(a[1])
}
fn mix(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
fn px(p: Point, w: usize, h: usize) -> Point {
    [p[0] * w as f64, p[1] * h as f64]
}

/// Positive turns mean TL/TR/BR/BL in the y-down raster. Threshold in
/// destination pixel area, not the arbitrary normalized-coordinate chart.
pub(super) fn quad_ok(q: &Quad, w: usize, h: usize) -> bool {
    let q = q.map(|p| px(p, w, h));
    q.iter().flatten().all(|v| v.is_finite())
        && (0..4).all(|i| orient(q[i], q[(i + 1) % 4], q[(i + 2) % 4]) > 1e-4)
        && (0..4).map(|i| cross(q[i], q[(i + 1) % 4])).sum::<f64>() > 2.
}

pub(super) fn inside(q: &Quad, p: Point) -> bool {
    (0..4).all(|i| orient(q[i], q[(i + 1) % 4], p) >= -1e-12)
}

/// Signed turn of each triplet under linearly animated corners is a
/// quadratic. Its actual minimum, not just endpoint winding, must be valid.
pub(super) fn interval_ok(a: &Quad, b: &Quad, w: usize, h: usize) -> bool {
    let a = a.map(|p| px(p, w, h));
    let b = b.map(|p| px(p, w, h));
    let minimum = |y0: f64, ym: f64, y1: f64| {
        let aa = 2. * (y0 + y1 - 2. * ym);
        let bb = y1 - y0 - aa;
        let mut min = y0.min(y1);
        if aa > 0. {
            let t = -bb / (2. * aa);
            if (0.0..=1.).contains(&t) {
                min = min.min(aa * t * t + bb * t + y0);
            }
        }
        min
    };
    let m: Quad = std::array::from_fn(|i| mix(a[i], b[i], 0.5));
    let area2 = |q: &Quad| (0..4).map(|i| cross(q[i], q[(i + 1) % 4])).sum::<f64>();
    minimum(area2(&a), area2(&m), area2(&b)) > 2.
        && (0..4).all(|i| {
            let j = (i + 1) % 4;
            let k = (i + 2) % 4;
            let v = minimum(
                orient(a[i], a[j], a[k]),
                orient(m[i], m[j], m[k]),
                orient(b[i], b[j], b[k]),
            );
            v.is_finite() && v > 1e-4
        })
}

pub(super) struct Map {
    m: [f64; 8],
    origin: Point,
    sign: f64,
    w: usize,
    h: usize,
}
impl Map {
    pub(super) fn new(
        reference: &Quad,
        destination: &Quad,
        w: usize,
        h: usize,
    ) -> Result<Self, String> {
        if !quad_ok(reference, w, h) || !quad_ok(destination, w, h) {
            return Err("projective roto quad folds or degenerates".into());
        }
        // Existing pin solver accepts arbitrary source/destination quads and
        // rebases the normalization if h33=1 at the screen origin is impossible.
        // Use normalized coordinates, then explicitly verify the pixel error.
        let (m, origin) = crate::planar::pin_inverse(reference, destination)
            .ok_or("projective roto homography cannot reproject its four pairs")?;
        let den = reference.map(|p| m[6] * (p[0] - origin[0]) + m[7] * (p[1] - origin[1]) + 1.);
        let bound = den.iter().map(|v| v.abs()).fold(0f64, f64::max);
        if !bound.is_finite()
            || bound <= 0.
            || den
                .iter()
                .any(|d| d.abs() <= 1e-8 * bound || d.signum() != den[0].signum())
        {
            return Err("projective roto crosses or approaches a projective horizon".into());
        }
        let map = Self {
            m,
            origin,
            sign: den[0].signum(),
            w,
            h,
        };
        for (s, d) in reference.iter().zip(destination) {
            let q = project(map.homogeneous(*s)?)?;
            if len(sub(q, px(*d, w, h))) > 1e-5 {
                return Err("projective roto corner reprojection exceeds 0.00001 pixel".into());
            }
        }
        Ok(map)
    }
    pub(super) fn point(&self, p: Point) -> Result<Point, String> {
        project(self.homogeneous(p)?)
    }
    /// Inverse of this very same fitted homogeneous map (not a second fit).
    /// Coefficients map normalized destination coordinates to source chart.
    /// Retains positive homogeneous denominator over the admitted unit quad.
    pub(super) fn inverse_unit_chart(&self) -> Result<InverseChart, String> {
        let m = &self.m;
        let a = [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], 1.]];
        let mut adj = [[0.; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                let r0 = (j + 1) % 3;
                let r1 = (j + 2) % 3;
                let c0 = (i + 1) % 3;
                let c1 = (i + 2) % 3;
                adj[i][j] = a[r0][c0] * a[r1][c1] - a[r0][c1] * a[r1][c0];
            }
        }
        let scale = adj.iter().flatten().map(|x| x.abs()).fold(0., f64::max);
        if !scale.is_finite() || scale <= 0. {
            return Err("plate insert inverse chart is singular".into());
        }
        for row in &mut adj {
            for v in row {
                *v /= scale;
            }
        }
        // Map from source coordinates rebased at `origin` back to the
        // original unshifted UV chart. A common sign cancels projectively.
        for i in 0..2 {
            for j in 0..3 {
                adj[i][j] += self.origin[i] * adj[2][j];
            }
        }
        let q = self.point([0.5, 0.5])?;
        let mid = [q[0] / self.w as f64, q[1] / self.h as f64, 1.];
        let sign = adj[2][0]
            .mul_add(mid[0], adj[2][1].mul_add(mid[1], adj[2][2]))
            .signum();
        for row in &mut adj {
            for v in row {
                *v *= sign;
            }
        }
        let chart = InverseChart {
            m: adj,
            w: self.w,
            h: self.h,
        };
        for uv in [[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0.5, 0.5]] {
            let q = chart.homogeneous(self.point(uv)?)?;
            if (q[0] / q[2] - uv[0]).abs() > 1e-10 || (q[1] / q[2] - uv[1]).abs() > 1e-10 {
                return Err(
                    "plate insert inverse chart reprojection is numerically unresolved".into(),
                );
            }
        }
        Ok(chart)
    }
    fn homogeneous(&self, p: Point) -> Result<HPoint, String> {
        let [x, y] = sub(p, self.origin);
        let h = &self.m;
        let s = self.sign;
        let v = [
            s * (h[0] * x + h[1] * y + h[2]) * self.w as f64,
            s * (h[3] * x + h[4] * y + h[5]) * self.h as f64,
            s * (h[6] * x + h[7] * y + 1.),
        ];
        if v[2] <= 0. || v.iter().any(|v| !v.is_finite()) {
            return Err("projective roto control crosses a projective horizon".into());
        }
        Ok(v)
    }
}

/// One native inverse chart evaluated only on actual clipped visible pieces.
pub(super) struct InverseChart {
    m: [[f64; 3]; 3],
    w: usize,
    h: usize,
}
impl InverseChart {
    pub(super) fn homogeneous(&self, p: Point) -> Result<HPoint, String> {
        let x = p[0] / self.w as f64;
        let y = p[1] / self.h as f64;
        let v = self.m.map(|r| r[0].mul_add(x, r[1].mul_add(y, r[2])));
        let span = self.m[2][0].abs() * x.abs() + self.m[2][1].abs() * y.abs() + self.m[2][2].abs();
        if v.iter().any(|x| !x.is_finite()) || v[2] <= 0. || v[2] < 1e-8 * span {
            return Err("plate insert inverse chart approaches projective horizon".into());
        }
        Ok(v)
    }
}

fn project(q: HPoint) -> Result<Point, String> {
    let p = [q[0] / q[2], q[1] / q[2]];
    if q[2] <= 0. || p.iter().any(|v| !v.is_finite()) {
        Err("projective roto nonfinite rational curve".into())
    } else {
        Ok(p)
    }
}
fn midpoint(a: HPoint, b: HPoint) -> HPoint {
    std::array::from_fn(|i| (a[i] + b[i]) * 0.5)
}
fn chord_distance(p: Point, a: Point, b: Point) -> f64 {
    let d = sub(b, a);
    let u = if dot(d, d) > 0. {
        (dot(sub(p, a), d) / dot(d, d)).clamp(0., 1.)
    } else {
        0.
    };
    len(sub(p, mix(a, b, u)))
}
fn split(q: [HPoint; 4]) -> ([HPoint; 4], [HPoint; 4]) {
    let a = midpoint(q[0], q[1]);
    let b = midpoint(q[1], q[2]);
    let c = midpoint(q[2], q[3]);
    let ab = midpoint(a, b);
    let bc = midpoint(b, c);
    let mid = midpoint(ab, bc);
    ([q[0], a, ab, mid], [mid, bc, c, q[3]])
}

// A positive-weight rational cubic whose scalar projected control
// coordinates are nondecreasing has strictly increasing chord projection
// in its interior (derivative is a positive-factor covariance of degree
// index and scalar controls under the normalized Bernstein weights).
// This certifies each accepted compound curve piece cannot loop over itself.
fn monotone_chord(p: [Point; 4]) -> bool {
    let d = sub(p[3], p[0]);
    let span = dot(d, d);
    if !span.is_finite() || span <= 1e-20 {
        return false;
    }
    let a = dot(sub(p[1], p[0]), d);
    let b = dot(sub(p[2], p[0]), d);
    a >= 0. && b >= a && span >= b
}
/// Certify adjacent rational pieces only meet at their shared endpoint.
/// Their positive-weight convex hulls must lie in opposite open halfplanes
/// through that point (controls coincident with it are harmless). Find a
/// strict common semicircle for vectors towards the endpoint from the
/// previous piece and away from it on the next.
fn certify_joins(pieces: &[[Point; 4]]) -> Result<(), String> {
    for (i, before) in pieces.iter().enumerate() {
        crate::guard::check();
        let after = &pieces[(i + 1) % pieces.len()];
        let p = before[3];
        if p != after[0] {
            return Err(
                "projective roto compound rational pieces do not share an exact endpoint".into(),
            );
        }
        let mut angles = [0.; 6];
        let mut vectors = [[0.; 2]; 6];
        let mut count = 0;
        for v in before[..3]
            .iter()
            .map(|q| sub(p, *q))
            .chain(after[1..].iter().map(|q| sub(*q, p)))
        {
            if v == [0., 0.] {
                continue;
            }
            let n = len(v);
            if !n.is_finite() || n == 0. {
                return Err(
                    "projective roto compound adjacent curve direction is degenerate".into(),
                );
            }
            let u = [v[0] / n, v[1] / n];
            vectors[count] = u;
            angles[count] = u[1].atan2(u[0]);
            count += 1;
        }
        if count < 2 {
            return Err(
                "projective roto compound adjacent curve has no certified direction".into(),
            );
        }
        let a = &mut angles[..count];
        a.sort_unstable_by(f64::total_cmp);
        let mut gap = -1.0f64;
        let mut start = 0.;
        for j in 0..count {
            let next = if j + 1 < count {
                a[j + 1]
            } else {
                a[0] + std::f64::consts::TAU
            };
            if next - a[j] > gap {
                gap = next - a[j];
                start = next;
            }
        }
        let width = std::f64::consts::TAU - gap;
        if width >= std::f64::consts::PI - 1e-9 {
            return Err("projective roto compound adjacent rational pieces may overlap or reverse at their endpoint".into());
        }
        let center = start + width * 0.5;
        let n = [center.cos(), center.sin()];
        if vectors[..count].iter().any(|v| dot(n, *v) <= 1e-9) {
            return Err("projective roto compound adjacent curve hull separation is not numerically certified".into());
        }
    }
    Ok(())
}
/// Positive homogeneous Bernstein weights put the exact rational curve in
/// the convex hull of its projected control points. The distance to the
/// *finite* chord (not its infinite line) bounds curve-to-chord deviation.
fn flatten_one(
    poly: &mut Vec<Point>,
    q: [HPoint; 4],
    tolerance: f64,
    depth: usize,
    limit: usize,
    pieces: &mut Option<Vec<[Point; 4]>>,
) -> Result<(), String> {
    crate::guard::check();
    let p = [
        project(q[0])?,
        project(q[1])?,
        project(q[2])?,
        project(q[3])?,
    ];
    if chord_distance(p[1], p[0], p[3]).max(chord_distance(p[2], p[0], p[3])) <= tolerance
        && (pieces.is_none() || monotone_chord(p))
    {
        if poly.len() >= limit {
            return Err("projective roto flattened vertex budget exceeded; simplify curve or increase tolerance".into());
        }
        if poly.last().map_or(true, |q| len(sub(*q, p[0])) > 1e-10) {
            if poly.len() == poly.capacity() {
                let room = (limit - poly.len()).min(poly.capacity().max(1));
                poly.try_reserve_exact(room)
                    .map_err(|e| format!("projective roto polygon growth: {e}"))?;
            }
            poly.push(p[0]);
            if let Some(pieces) = pieces {
                if pieces.len() == pieces.capacity() {
                    let room = (limit - pieces.len()).min(pieces.capacity().max(1));
                    pieces
                        .try_reserve_exact(room)
                        .map_err(|e| format!("projective roto compound curve hull growth: {e}"))?;
                }
                pieces.push(p);
            }
        } else if pieces.is_some() {
            return Err(
                "projective roto compound curve pieces collapse below numeric separation".into(),
            );
        }
        return Ok(());
    }
    if depth >= 22 {
        return Err(
            "projective roto cannot meet requested curve tolerance within subdivision depth".into(),
        );
    }
    let (left, right) = split(q);
    flatten_one(poly, left, tolerance, depth + 1, limit, pieces)?;
    flatten_one(poly, right, tolerance, depth + 1, limit, pieces)
}

pub(super) fn flatten(
    map: &Map,
    curves: &[[Point; 4]],
    tolerance: f64,
) -> Result<Vec<Point>, String> {
    crate::resource_limits::reserve(MAX_VERTICES * std::mem::size_of::<Point>())?;
    let mut budget = MAX_INTERSECTION_CHECKS;
    // The established single-contour route retains its original capacity
    // and ordering; compound contours use fallible smaller allocations.
    flatten_limited(
        map,
        curves,
        tolerance,
        MAX_VERTICES,
        MAX_VERTICES,
        false,
        &mut budget,
    )
}
fn flatten_limited(
    map: &Map,
    curves: &[[Point; 4]],
    tolerance: f64,
    limit: usize,
    initial: usize,
    strict_topology: bool,
    intersections: &mut usize,
) -> Result<Vec<Point>, String> {
    if limit < 3 {
        return Err("projective roto aggregate flattened vertex budget exceeded".into());
    }
    let mut poly = Vec::new();
    let mut pieces = if strict_topology {
        Some(Vec::new())
    } else {
        None
    };
    poly.try_reserve_exact(initial.min(limit))
        .map_err(|e| format!("projective roto polygon allocation: {e}"))?;
    for c in curves {
        let q = [
            map.homogeneous(c[0])?,
            map.homogeneous(c[1])?,
            map.homogeneous(c[2])?,
            map.homogeneous(c[3])?,
        ];
        flatten_one(&mut poly, q, tolerance, 0, limit, &mut pieces)?;
    }
    if poly.len() > 1 && len(sub(poly[0], *poly.last().unwrap())) <= 1e-10 {
        if strict_topology {
            return Err("projective roto compound final curve piece collapses".into());
        }
        poly.pop();
    }
    if let Some(pieces) = pieces {
        if pieces.len() != poly.len() || pieces.len() < 3 {
            return Err("projective roto compound curve hull count mismatch".into());
        }
        certify_joins(&pieces)?;
    }
    simple_bounded(&poly, intersections)?;
    Ok(poly)
}

pub(super) struct CompoundContour {
    pub(super) hole: bool,
    pub(super) polygon: Vec<Point>,
}
/// All contours share a pole-free homography and have a single aggregate
/// vertex/intersection/work budget. Cross-contour separation includes both
/// rational curve-to-chord error bounds; do not accept a near-touch whose
/// topology cannot be certified at the chosen tolerance.
pub(super) fn flatten_compound(
    map: &Map,
    contours: &[(bool, Vec<[Point; 4]>)],
    tolerance: f64,
) -> Result<Vec<CompoundContour>, String> {
    if !(1..=32).contains(&contours.len()) || contours[0].0 {
        return Err(
            "projective roto compound requires one outer and at most 31 additional contours".into(),
        );
    }
    crate::resource_limits::reserve(
        2 * MAX_VERTICES * (std::mem::size_of::<Point>() + std::mem::size_of::<[Point; 4]>()),
    )?;
    let mut remaining = MAX_VERTICES;
    let mut intersections = MAX_INTERSECTION_CHECKS;
    let mut out = Vec::with_capacity(contours.len());
    for (hole, curves) in contours {
        crate::guard::check();
        let polygon = flatten_limited(
            map,
            curves,
            tolerance,
            remaining,
            curves.len().saturating_mul(4).max(3),
            true,
            &mut intersections,
        )?;
        remaining -= polygon.len();
        out.push(CompoundContour {
            hole: *hole,
            polygon,
        });
    }
    compound_topology(&out, tolerance, &mut intersections)?;
    Ok(out)
}
fn near_collinear(a: Point, b: Point, c: Point) -> bool {
    orient(a, b, c).abs() <= 1e-9 * len(sub(b, a)).max(1.)
}
fn bbox(a: Point, b: Point) -> [f64; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[0].max(b[0]),
        a[1].max(b[1]),
    ]
}
fn overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] + 1e-9 && b[0] <= a[2] + 1e-9 && a[1] <= b[3] + 1e-9 && b[1] <= a[3] + 1e-9
}
fn on_segment(a: Point, b: Point, p: Point) -> bool {
    near_collinear(a, b, p) && overlap(bbox(a, b), bbox(p, p))
}
fn intersects(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (ab_c, ab_d, cd_a, cd_b) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    (ab_c.signum() != ab_d.signum()
        && ab_c != 0.
        && ab_d != 0.
        && cd_a.signum() != cd_b.signum()
        && cd_a != 0.
        && cd_b != 0.)
        || on_segment(a, b, c)
        || on_segment(a, b, d)
        || on_segment(c, d, a)
        || on_segment(c, d, b)
}

/// Signed-area AA represents a simple boundary (no multi-winding paint).
/// Reject ambiguous crossings/touches instead of quietly inventing fill.
fn polygon_area2(poly: &[Point]) -> f64 {
    let o = poly[0];
    (0..poly.len())
        .map(|i| cross(sub(poly[i], o), sub(poly[(i + 1) % poly.len()], o)))
        .sum()
}
#[cfg(test)]
fn simple(poly: &[Point]) -> Result<(), String> {
    let mut budget = MAX_INTERSECTION_CHECKS;
    simple_bounded(poly, &mut budget)
}
fn simple_bounded(poly: &[Point], budget: &mut usize) -> Result<(), String> {
    let n = poly.len();
    if n < 3 {
        return Err("projective roto contour collapses to fewer than three vertices".into());
    }
    // Translation-invariant area calculation to avoid cancellation far offscreen.
    let area = polygon_area2(poly);
    if !area.is_finite() || area.abs() < 1e-8 {
        return Err("projective roto contour has no finite enclosed area".into());
    }
    let mut order = Vec::new();
    crate::resource_limits::reserve(
        n.checked_mul(std::mem::size_of::<(usize, [f64; 4])>())
            .ok_or("projective roto intersection allocation overflow")?,
    )?;
    order
        .try_reserve_exact(n)
        .map_err(|e| format!("projective roto intersection workspace: {e}"))?;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let c = poly[(i + 2) % n];
        if near_collinear(a, b, c) && dot(sub(b, a), sub(c, b)) < 0. {
            return Err("projective roto contour reverses over an adjacent edge".into());
        }
        order.push((i, bbox(a, b)));
    }
    order.sort_unstable_by(|a, b| a.1[0].total_cmp(&b.1[0]));
    for (pos, &(i, bi)) in order.iter().enumerate() {
        crate::guard::check();
        for &(j, bj) in &order[pos + 1..] {
            if bj[0] > bi[2] + 1e-9 {
                break;
            }
            *budget = budget
                .checked_sub(1)
                .ok_or("projective roto contour intersection work budget exceeded")?;
            if (i + 1) % n == j || (j + 1) % n == i || !overlap(bi, bj) {
                continue;
            }
            if intersects(poly[i], poly[(i + 1) % n], poly[j], poly[(j + 1) % n]) {
                return Err("projective roto requires one simple closed contour; self-intersection or touch".into());
            }
        }
    }
    Ok(())
}

/// Return strict containment of a point with an explicit boundary refusal.
/// Inter-contour edge clearance is checked first, so the parity result
/// represents the entire nonintersecting contour, not a sampled pixel test.
fn contains_point(poly: &[Point], p: Point, budget: &mut usize) -> Result<bool, String> {
    let mut inside = false;
    for i in 0..poly.len() {
        *budget = budget
            .checked_sub(1)
            .ok_or("projective roto compound topology work budget exceeded")?;
        if i % 1024 == 0 {
            crate::guard::check();
        }
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        if on_segment(a, b, p) {
            return Err("projective roto compound contours touch".into());
        }
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (b[0] - a[0]) * ((p[1] - a[1]) / (b[1] - a[1]));
            if !x.is_finite() {
                return Err("projective roto nonfinite containment crossing".into());
            }
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    Ok(inside)
}
fn cross_distance(a: Point, b: Point, c: Point, d: Point) -> f64 {
    if intersects(a, b, c, d) {
        0.
    } else {
        chord_distance(a, c, d)
            .min(chord_distance(b, c, d))
            .min(chord_distance(c, a, b))
            .min(chord_distance(d, a, b))
    }
}
fn compound_topology(
    contours: &[CompoundContour],
    tolerance: f64,
    budget: &mut usize,
) -> Result<(), String> {
    // A positive homogeneous Bernstein curve lies within tolerance of its
    // finite projected chord. A 2*tolerance separation plus round-off
    // margin between different approximated edges certifies no crossing or
    // touch between their actual rational curves.
    let margin = 2. * tolerance + 1e-8;
    let n: usize = contours.iter().map(|c| c.polygon.len()).sum();
    crate::resource_limits::reserve(
        n.checked_mul(std::mem::size_of::<(usize, usize, [f64; 4])>())
            .ok_or("projective roto compound edge allocation overflow")?,
    )?;
    let mut edges = Vec::new();
    edges
        .try_reserve_exact(n)
        .map_err(|e| format!("projective roto compound edge allocation: {e}"))?;
    for (j, c) in contours.iter().enumerate() {
        for i in 0..c.polygon.len() {
            edges.push((
                j,
                i,
                bbox(c.polygon[i], c.polygon[(i + 1) % c.polygon.len()]),
            ));
        }
    }
    edges.sort_unstable_by(|a, b| a.2[0].total_cmp(&b.2[0]));
    for (pos, &(ca, ia, a)) in edges.iter().enumerate() {
        crate::guard::check();
        for &(cb, ib, b) in &edges[pos + 1..] {
            if b[0] > a[2] + margin {
                break;
            }
            *budget = budget
                .checked_sub(1)
                .ok_or("projective roto compound intersection work budget exceeded")?;
            if b[1] > a[3] + margin || a[1] > b[3] + margin {
                continue;
            }
            let pa = &contours[ca].polygon;
            let pb = &contours[cb].polygon;
            if ca == cb && ((ia + 1) % pa.len() == ib || (ib + 1) % pa.len() == ia) {
                continue;
            }
            if cross_distance(
                pa[ia],
                pa[(ia + 1) % pa.len()],
                pb[ib],
                pb[(ib + 1) % pb.len()],
            ) <= margin
            {
                return Err("projective roto compound contours cross, touch, or are too close for the curve tolerance; simplify or separate the contours".into());
            }
        }
    }
    // With disjoint boundaries, one test point per contour suffices.
    // Explicit islands may not be nested inside any other contour; holes
    // must be strictly inside exactly one island, never inside a hole.
    for (i, c) in contours.iter().enumerate() {
        let mut islands = 0usize;
        let mut holes = 0usize;
        for (j, other) in contours.iter().enumerate() {
            if i == j {
                continue;
            }
            if contains_point(&other.polygon, c.polygon[0], budget)? {
                if other.hole {
                    holes += 1;
                } else {
                    islands += 1;
                }
            }
        }
        if (!c.hole && (islands != 0 || holes != 0)) || (c.hole && (islands != 1 || holes != 0)) {
            return Err("projective roto compound islands must be disjoint; each hole must be strictly inside exactly one island and may not be nested in a hole".into());
        }
    }
    Ok(())
}

// Integral average of clamp(q(t), 0, 1) for affine q. Exact across
// intersections with both vertical pixel boundaries, including canvas clips.
fn clipped_average(a: f64, b: f64) -> f64 {
    let (lo, hi) = (a.min(b), a.max(b));
    if hi <= 0. {
        return 0.;
    }
    if lo >= 1. {
        return 1.;
    }
    if lo >= 0. && hi <= 1. {
        return (lo + hi) * 0.5;
    }
    let f = |v: f64| {
        if v <= 0. {
            0.
        } else if v < 1. {
            0.5 * v * v
        } else {
            v - 0.5
        }
    };
    ((f(hi) - f(lo)) / (hi - lo)).clamp(0., 1.)
}

/// Difference-form analytic integration: each directed edge contributes
/// winding area to every pixel to its right; prefix sum the exact row
/// integrals. A simple contour gives binary winding almost everywhere.
/// Offscreen edges, vertical & horizontal clip intersections are exact.
pub(super) fn raster(poly: &[Point], w: usize, h: usize) -> Result<Vec<f64>, String> {
    let (stride, mut acc) = coverage_buffer(w, h)?;
    let mut work = MAX_EDGE_WORK;
    integrate(poly, 1., w, h, stride, &mut acc, &mut work)?;
    finish_coverage(acc, w, h, stride, true)
}
/// Sum signed exact cell integrals of disjoint flattened islands minus
/// their holes before clamping once. Never approximate a subpixel set
/// difference by multiplying independently antialiased raster masks.
pub(super) fn raster_compound(
    contours: &[CompoundContour],
    w: usize,
    h: usize,
) -> Result<Vec<f64>, String> {
    let (stride, mut acc) = coverage_buffer(w, h)?;
    let mut work = MAX_EDGE_WORK;
    for c in contours {
        let area = polygon_area2(&c.polygon);
        if !area.is_finite() || area.abs() < 1e-8 {
            return Err("projective roto compound contour has no finite enclosed area".into());
        }
        // Positive signed area (y-down) produces a negative integral in
        // this edge-to-right convention. Normalize orientation independent
        // of explicit role; holes subtract actual cell area.
        let weight = -area.signum() * if c.hole { -1. } else { 1. };
        integrate(&c.polygon, weight, w, h, stride, &mut acc, &mut work)?;
    }
    finish_coverage(acc, w, h, stride, false)
}
fn coverage_buffer(w: usize, h: usize) -> Result<(usize, Vec<f64>), String> {
    if w == 0 || h == 0 {
        return Err("projective roto empty raster".into());
    }
    let stride = w.checked_add(1).ok_or("projective roto stride overflow")?;
    let n = stride
        .checked_mul(h)
        .ok_or("projective roto raster overflow")?;
    crate::resource_limits::reserve(
        n.checked_mul(8)
            .ok_or("projective roto raster bytes overflow")?,
    )?;
    let mut acc = Vec::<f64>::new();
    acc.try_reserve_exact(n)
        .map_err(|e| format!("projective roto coverage allocation: {e}"))?;
    acc.resize(n, 0.);
    Ok((stride, acc))
}
fn integrate(
    poly: &[Point],
    weight: f64,
    w: usize,
    h: usize,
    stride: usize,
    acc: &mut [f64],
    work: &mut usize,
) -> Result<(), String> {
    for i in 0..poly.len() {
        crate::guard::check();
        let mut a = poly[i];
        let mut b = poly[(i + 1) % poly.len()];
        if a[1] == b[1] {
            continue;
        }
        let sign = if a[1] < b[1] {
            1.
        } else {
            std::mem::swap(&mut a, &mut b);
            -1.
        };
        let first = a[1].floor().clamp(0., h as f64) as usize;
        let end = b[1].ceil().clamp(0., h as f64) as usize;
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        for y in first..end {
            if y % 1024 == 0 {
                crate::guard::check();
            }
            let yl = (y as f64).max(a[1]);
            let yh = (y as f64 + 1.).min(b[1]);
            if yh <= yl {
                continue;
            }
            // Interpolate bounded fractions rather than forming dx/dy,
            // which can overflow on a perfectly valid near-horizontal edge.
            let xa = a[0] + dx * ((yl - a[1]) / dy);
            let xb = a[0] + dx * ((yh - a[1]) / dy);
            let left = xa.min(xb).floor().clamp(0., w as f64) as usize;
            let right = xa.max(xb).ceil().clamp(0., w as f64) as usize;
            *work = work
                .checked_sub(1 + right - left)
                .ok_or("projective roto coverage work budget exceeded")?;
            let scale = sign * (yh - yl) * weight;
            let row = y * stride;
            let mut prev = 0.;
            for x in left..right {
                let v = scale * clipped_average(x as f64 + 1. - xa, x as f64 + 1. - xb);
                acc[row + x] += v - prev;
                prev = v;
            }
            acc[row + right] += scale - prev;
        }
    }
    Ok(())
}
fn finish_coverage(
    mut acc: Vec<f64>,
    w: usize,
    h: usize,
    stride: usize,
    absolute: bool,
) -> Result<Vec<f64>, String> {
    // Compact in-place to avoid retaining a second full float coverage plane.
    for y in 0..h {
        if y % 1024 == 0 {
            crate::guard::check();
        }
        let mut sum = 0.;
        for x in 0..w {
            sum += acc[y * stride + x];
            if !sum.is_finite() || sum.abs() > 1.000001 || (!absolute && sum < -0.000001) {
                return Err("projective roto invalid integrated winding coverage".into());
            }
            acc[y * w + x] = if absolute {
                sum.abs().min(1.)
            } else {
                sum.clamp(0., 1.)
            };
        }
    }
    acc.truncate(w * h);
    Ok(acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Independent direct Sutherland-Hodgman pixel-cell clipping and shoelace:
    // no directed-edge integration, prefix sum or clipped-average reuse.
    fn clip(poly: &[Point], axis: usize, b: f64, above: bool) -> Vec<Point> {
        if poly.is_empty() {
            return vec![];
        }
        let inside = |p: Point| if above { p[axis] >= b } else { p[axis] <= b };
        let mut out = vec![];
        let mut prev = *poly.last().unwrap();
        for &p in poly {
            if inside(prev) != inside(p) {
                let t = (b - prev[axis]) / (p[axis] - prev[axis]);
                out.push([
                    prev[0] + t * (p[0] - prev[0]),
                    prev[1] + t * (p[1] - prev[1]),
                ]);
            }
            if inside(p) {
                out.push(p);
            }
            prev = p;
        }
        out
    }
    fn oracle(poly: &[Point], w: usize, h: usize) -> Vec<f64> {
        (0..w * h)
            .map(|i| {
                let x = (i % w) as f64;
                let y = (i / w) as f64;
                let p = clip(poly, 0, x, true);
                let p = clip(&p, 0, x + 1., false);
                let p = clip(&p, 1, y, true);
                let p = clip(&p, 1, y + 1., false);
                if p.len() < 3 {
                    return 0.;
                }
                // independent local-to-cell shoelace
                (0..p.len())
                    .map(|k| {
                        let a = p[k];
                        let b = p[(k + 1) % p.len()];
                        (a[0] - x) * (b[1] - y) - (a[1] - y) * (b[0] - x)
                    })
                    .sum::<f64>()
                    .abs()
                    * 0.5
            })
            .collect()
    }
    fn error(a: &[f64], b: &[f64]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0., f64::max)
    }
    #[test]
    fn exact_offscreen_subpixel_polygon_against_direct_cell_clipping() {
        let q = [[-2.2, 1.25], [3.8, -1.3], [9.1, 2.7], [5.2, 7.0]];
        simple(&q).unwrap();
        let want = oracle(&q, 8, 6);
        let got = raster(&q, 8, 6).unwrap();
        let e = error(&want, &got);
        assert!(e < 2e-12, "area integration {e}");
        let reverse = q.iter().copied().rev().collect::<Vec<_>>();
        assert!(error(&raster(&reverse, 8, 6).unwrap(), &want) < 2e-12);
        let tri = [[0., 0.], [1., 0.], [0., 1.]];
        let t = raster(&tri, 1, 1).unwrap();
        assert!((t[0] - 0.5).abs() < 1e-12);
        let near_horizontal = [[0., 1e-310], [1., 2e-310], [1., 1.], [0., 1.]];
        assert!((raster(&near_horizontal, 1, 1).unwrap()[0] - 1.).abs() < 1e-12);
    }
    fn bez(c: &[Point; 4], u: f64) -> Point {
        let v = 1. - u;
        std::array::from_fn(|i| {
            v * v * v * c[0][i]
                + 3. * v * v * u * c[1][i]
                + 3. * v * u * u * c[2][i]
                + u * u * u * c[3][i]
        })
    }
    #[test]
    fn genuine_rational_cubic_matches_dense_direct_projection_and_beats_naive_handles() {
        let (w, h) = (36, 28);
        let src = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        // Known explicit perspective, independently evaluated. Dest quad
        // remains convex and all reference denominators are positive.
        let hmap = |p: Point| {
            let d = 1. + 0.72 * p[0] - 0.28 * p[1];
            [
                (1.24 * p[0] + 0.10 * p[1] - 0.16) / d,
                (0.14 * p[0] + 0.91 * p[1] + 0.06) / d,
            ]
        };
        let dest = src.map(hmap);
        let curves = [
            [[0.18, 0.50], [0.12, 0.25], [0.34, 0.12], [0.50, 0.16]],
            [[0.50, 0.16], [0.78, 0.20], [0.92, 0.28], [0.83, 0.51]],
            [[0.83, 0.51], [0.78, 0.78], [0.66, 0.91], [0.49, 0.83]],
            [[0.49, 0.83], [0.23, 0.80], [0.13, 0.67], [0.18, 0.50]],
        ];
        let map = Map::new(&src, &dest, w, h).unwrap();
        let poly = flatten(&map, &curves, 0.001).unwrap();
        let actual = raster(&poly, w, h).unwrap();
        let mut dense = vec![];
        let mut naive = vec![];
        for c in &curves {
            let wrong = c.map(|p| px(hmap(p), w, h));
            for i in 0..1024 {
                let u = i as f64 / 1024.;
                dense.push(px(hmap(bez(c, u)), w, h));
                naive.push(bez(&wrong, u));
            }
        }
        let truth = oracle(&dense, w, h);
        let true_error = error(&actual, &truth);
        let naive_error = error(&oracle(&naive, w, h), &truth);
        println!("rational max pixel coverage error {true_error:.6e}, wrong Cartesian-handle error {naive_error:.6e}, vertices {}",poly.len());
        assert!(true_error < 0.003 && naive_error > 0.03 && naive_error > 10. * true_error);
    }
    #[test]
    fn valid_endpoints_cannot_hide_intermediate_fold_or_self_intersection() {
        let a = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let b = [[1., 1.], [0., 1.], [0., 0.], [1., 0.]];
        assert!(quad_ok(&a, 80, 60) && quad_ok(&b, 80, 60));
        assert!(!interval_ok(&a, &b, 80, 60));
        let bad = [[0., 0.], [4., 4.], [0., 4.], [4., 0.]];
        assert!(simple(&bad).is_err());
        assert!(Map::new(&a, &bad, 80, 60).is_err());
    }
    fn contour(hole: bool, p: Vec<Point>) -> CompoundContour {
        simple(&p).unwrap();
        CompoundContour { hole, polygon: p }
    }
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }
    fn compound_oracle(contours: &[CompoundContour], w: usize, h: usize) -> Vec<f64> {
        let mut area = vec![0.; w * h];
        for c in contours {
            let p = oracle(&c.polygon, w, h);
            for (a, v) in area.iter_mut().zip(p) {
                *a += if c.hole { -v } else { v };
            }
        }
        area
    }
    #[test]
    fn compound_cell_area_is_exact_and_not_raster_alpha_subtraction() {
        let (w, h) = (8, 6);
        let mut contours = vec![
            contour(false, rect(0.1, 0.2, 5.8, 5.7)),
            contour(true, rect(0.35, 0.4, 2.7, 2.6)),
            contour(false, rect(6.15, 1.25, 8.6, 4.4)),
        ];
        let mut budget = MAX_INTERSECTION_CHECKS;
        compound_topology(&contours, 0.001, &mut budget).unwrap();
        let want = compound_oracle(&contours, w, h);
        let got = raster_compound(&contours, w, h).unwrap();
        let e = error(&want, &got);
        assert!(e < 2e-12, "{e}");
        assert!((got[0] - (0.9 * 0.8 - 0.65 * 0.6)).abs() < 2e-12);
        // Multiply two fractional alpha images would give incorrect .4392,
        // not the true .33 visible area in this shared edge pixel.
        assert!((got[0] - 0.9 * 0.8 * (1. - 0.65 * 0.6)).abs() > 0.1);
        for c in &mut contours {
            c.polygon.reverse();
        }
        assert!(error(&raster_compound(&contours, w, h).unwrap(), &want) < 2e-12);
        println!(
            "compound direct cell clip error {e:.8e}; shared-edge exact coverage {:.6}",
            got[0]
        );
    }
    #[test]
    fn compound_rejects_overlap_touch_near_touch_and_invalid_containment() {
        let outer = || contour(false, rect(0.1, 0.2, 5.8, 5.7));
        for c in [
            vec![outer(), contour(true, rect(6.1, 0.5, 7.8, 2.5))], // outside hole
            vec![outer(), contour(false, rect(0.8, 0.9, 2.5, 3.))], // nested island
            vec![outer(), contour(false, rect(5.8, 0.3, 7.8, 2.5))], // touch
            vec![outer(), contour(false, rect(5.801, 0.3, 7.8, 2.5))], // clearance below 2*tolerance
            vec![outer(), contour(false, rect(5., 0.3, 7.8, 2.5))],    // cross
            vec![
                outer(),
                contour(true, rect(1., 1., 4., 4.)),
                contour(true, rect(2., 2., 3., 3.)),
            ], // nested holes
        ] {
            let mut budget = MAX_INTERSECTION_CHECKS;
            assert!(compound_topology(&c, 0.001, &mut budget).is_err());
        }
    }
    fn ellipse(cx: f64, cy: f64, rx: f64, ry: f64) -> Vec<[Point; 4]> {
        // Four ordinary reference cubics; exact projection of this authored
        // curve is evaluated independently for the dense oracle.
        let k = 0.5522847498307936;
        let a = [[cx + rx, cy], [cx, cy + ry], [cx - rx, cy], [cx, cy - ry]];
        let tangent = [[0., k * ry], [-k * rx, 0.], [0., -k * ry], [k * rx, 0.]];
        (0..4)
            .map(|i| {
                let j = (i + 1) % 4;
                [
                    a[i],
                    [a[i][0] + tangent[i][0], a[i][1] + tangent[i][1]],
                    [a[j][0] - tangent[j][0], a[j][1] - tangent[j][1]],
                    a[j],
                ]
            })
            .collect()
    }
    #[test]
    fn rational_compound_matches_independent_dense_projection() {
        let (w, h) = (40, 30);
        let src = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let hmap = |p: Point| {
            let d = 1. + 0.72 * p[0] - 0.28 * p[1];
            [
                (1.24 * p[0] + 0.1 * p[1] - 0.16) / d,
                (0.14 * p[0] + 0.91 * p[1] + 0.06) / d,
            ]
        };
        let map = Map::new(&src, &src.map(hmap), w, h).unwrap();
        let authored = vec![
            (false, ellipse(0.32, 0.47, 0.25, 0.34)),
            (true, ellipse(0.32, 0.47, 0.10, 0.15)),
            (false, ellipse(0.78, 0.50, 0.11, 0.22)),
        ];
        let actual = flatten_compound(&map, &authored, 0.001).unwrap();
        let dense = authored
            .iter()
            .map(|(hole, curves)| {
                let mut polygon = Vec::new();
                for c in curves {
                    for i in 0..1024 {
                        polygon.push(px(hmap(bez(c, i as f64 / 1024.)), w, h));
                    }
                }
                CompoundContour {
                    hole: *hole,
                    polygon,
                }
            })
            .collect::<Vec<_>>();
        let err = error(
            &raster_compound(&actual, w, h).unwrap(),
            &compound_oracle(&dense, w, h),
        );
        println!("true rational multi-contour max pixel area error {err:.8e}");
        assert!(err < 0.003, "{err}");
    }
}
